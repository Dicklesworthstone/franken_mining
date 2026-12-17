import { strFromU8, unzipSync } from "fflate";
import { costBridge, mara, reconcileCosts, salesRange, salesRows } from "../cost";
import { fingerprint } from "../gold-exports";

// Only for these byte-pinned releases, whose physical XML part numbers and
// visible sheet order agree. The period comes from the file digest.
function sheetCells(book: ArrayBuffer, part: number, title: string) {
  const path = "worksheets/sheet" + part;
  const xml = unzipSync(new Uint8Array(book), {
    filter: (f) => ["xl/workbook.xml", "xl/sharedStrings.xml", "xl/" + path + ".xml"].includes(f.name),
  });
  const read = (name: string) => {
    const bytes = xml[`xl/${name}.xml`];
    if (!bytes) throw Error("Missing workbook part");
    return new DOMParser().parseFromString(strFromU8(bytes), "application/xml");
  };
  const strings = [...read("sharedStrings").querySelectorAll("si")];
  if (read("workbook").querySelectorAll("sheet")[part - 1]?.getAttribute("name") !== title)
    throw Error("Check workbook sheet");
  const sheet = read(path);
  return (ref: string) => {
    const c = sheet.querySelector(`c[r="${ref}"]`);
    const v = c?.querySelector("v")?.textContent?.trim();
    if (!c || !v) throw Error("Missing cell");
    return c.getAttribute("t") === "s" ? strings[Number(v)]?.textContent?.trim() : v;
  };
}

// FACT (E826). Scan the whole operating interest row of each pinned table.
// Three 2025 regions need member weighting and cannot take a site share.
function checkSales(period: 0 | 1, cost: ReturnType<typeof sheetCells>, qtd: ReturnType<typeof sheetCells>) {
  const { totalRow } = mara[period];
  const columns = period === 0 ? "CDEFGHIJKLMNOPQRS" : "CDEFGHIJKLMN";
  const interestRow = totalRow - 8;
  if (cost("A" + interestRow) !== "Non-controlling interests") throw Error("Check the operating interest row.");
  // FACT (E818). The printed zero in Loulo-Gounkoto's 2025 column is withheld.
  if (period === 0 && (cost("N4") !== "Loulo-Gounkotoj" ||
      !cost("A43")?.includes("no operating or per ounce data is provided")))
    throw Error("Check the Loulo-Gounkoto suspension footnote.");
  if (period === 1 && [...columns].some(col => cost(col + "4")?.startsWith("Tongon")))
    throw Error("Recheck the Tongon column.");
  const eligible = new Set([...columns].filter(col =>
    !(period === 0 && "IMS".includes(col)) && Number(cost(col + interestRow)) !== 0));
  let matches = 0, checks = 0;
  for (const site of salesRows) {
    const point = site.periods[period];
    if (!point) continue;
    const { column, labelRow, interest, gross, rate, sold } = point;
    const label = site.aggregate ? "Nevada Gold Mines LLC" : site.name;
    const heading = site.aggregate ? "Nevada Gold Minesa" : site.name === "Loulo-Gounkoto" ? "Loulo-Gounkotoi" : site.name;
    const actual = { gross: Number(cost(column + "5")), sold: Number(cost(column + (totalRow + 1))),
      rate: Number(cost(column + (totalRow + 2))) };
    if (!eligible.delete(column) || cost(column + "4") !== heading ||
        qtd("A" + labelRow)?.replace(/\d+$/, "") !== `${label} (${100 * site.num / site.den}%)` ||
        Number(cost(column + interestRow)) !== interest ||
        actual.gross !== gross || actual.rate !== rate || actual.sold !== sold)
      throw Error(`Check the Q2 ${mara[period].year} sales basis for ${site.name}.`);
    checks++;
    if (salesRange(actual, site).overlaps) matches++;
  }
  if (eligible.size) throw Error("Missing cost-of-sales comparison.");
  return { matches, checks };
}

export async function checkMara(files: File[]) {
  if (files.length !== 4) throw Error("Choose all four original Q2 workbooks together.");
  const books = new Map<string, ArrayBuffer>();
  for (const file of files) {
    if (!file.size || file.size > 150000) throw Error("Check the original workbook sizes.");
    const bytes = await file.arrayBuffer();
    const hash = await fingerprint(bytes);
    if (books.has(hash)) throw Error("Duplicate workbook. Choose each original once.");
    books.set(hash, bytes);
  }
  const inputs = (period: 0 | 1) => {
    const p = mara[period];
    const cost = books.get(p.costHash), mine = books.get(p.mineHash);
    if (!cost || !mine) throw Error(`Q2 ${p.year} ${!cost ? "AISC" : "Mine Stats"} SHA-256 differs or the file is missing.`);
    const c = sheetCells(cost, 1, "Q2 " + p.year), m = sheetCells(mine, 5, "Minestats3");
    const col = p.column, total = p.totalRow;
    const sales = checkSales(period, c, sheetCells(mine, 1, "QTD"));
    if (!c(p.footnote)?.includes("both on an attributable basis using Barrick's ownership share") ||
        c("A5") !== "Cost of sales applicable to gold production" ||
        !["Cost of sales per ounce", "COS/oz"].includes(c("A" + (total + 2)) ?? "") ||
        Number(c(col + "5")) !== p.gross || Number(c(col + (total + 2))) !== p.grossRate)
      throw Error("Check the cost of sales and the share applied to it.");
    if (c(col + "4") !== "North Mara" || c("A" + total) !== "All-in sustaining costs" ||
        c("A" + (total + 1)) !== "Ounces sold - attributable basis (000s ounces)" ||
        !["AISC/oz", "All-in sustaining costs per ounce"].includes(c("A" + p.rateRow) ?? "") ||
        m("H2") !== "North Mara (84%)" || m("H3") !== String(p.year) ||
        m("A12") !== "Tonnes processed (thousands)" || m("A18") !== "Processed" ||
        m("A19") !== "Recovery rate (percent)" || m("A20") !== "Production (thousands of ounces)")
      throw Error("Check North Mara, the period and the attributable sales basis.");
    const entries = [];
    for (let row = 5; row <= total; ++row)
      entries.push({ label: c("A" + row), amount: Number(c(col + row)) });
    const { sum, lines } = reconcileCosts(period, entries);
    const values = { cost: Number(c(col + total)), sold: Number(c(col + (total + 1))),
      printed: Number(c(col + p.rateRow)), tonnesKt: Number(m("H12")), grade: Number(m("H18")),
      recovery: Number(m("H19")), produced: Number(m("H20")), lines };
    if (sum !== values.cost || Object.entries(p.values).some(([k, v]) => values[k as keyof typeof values] !== v))
      throw Error("Workbook values differ from this review.");
    return { values, sales, lines };
  };
  const a = inputs(0), b = inputs(1);
  return { ...costBridge(a.values, b.values), matches: a.sales.matches + b.sales.matches,
    checks: a.sales.checks + b.sales.checks, lines: a.lines + b.lines };
}

export function compare(book: ArrayBuffer, filing: ArrayBuffer, row: number, table: number) {
  const cell = sheetCells(book, 1, "QTD");
  const left = cell(`C${row}`);
  if (cell("C4") !== "Gold produced (000s ozs attributable share)" ||
      cell(`A${row}`) !== "Kibali (45%)" || !left || !/^\d+$/.test(left))
    throw Error("Check the workbook basis");

  // A template keeps even images and scripts inert. No filing nodes enter the live document.
  const template = document.createElement("template");
  template.innerHTML = new TextDecoder().decode(filing);
  const rows = template.content.querySelectorAll("table")[table - 1]?.rows;
  const line = (n: number) => [...(rows?.[n - 1]?.cells ?? [])].map((c) => c.textContent).join(" ").replace(/\s/g, "");
  const cells = rows?.[8]?.cells;
  const right = cells?.[2]?.textContent.trim();
  if (!/^goldproduction\(000ounces\)quarter/i.test(line(2)) ||
      cells?.[0]?.textContent.replace(/\s/g, "") !== "Kibali-Attributable45%(1)" ||
      !right || !/^\d+$/.test(right))
    throw Error("Check the filing basis");
  return Number(left) - Number(right);
}
