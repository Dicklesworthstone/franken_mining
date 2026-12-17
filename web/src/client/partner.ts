import { strFromU8, unzipSync } from "fflate";
import { costBridge, mara } from "../cost";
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
  const inputs = (p: typeof mara[number]) => {
    const cost = books.get(p.costHash), mine = books.get(p.mineHash);
    if (!cost || !mine) throw Error(`Q2 ${p.year} ${!cost ? "AISC" : "Mine Stats"} SHA-256 differs or the file is missing.`);
    const c = sheetCells(cost, 1, "Q2 " + p.year), m = sheetCells(mine, 5, "Minestats3");
    const col = p.column, total = p.totalRow;
    if (sheetCells(mine, 1, "QTD")("A19") !== "North Mara (84%)" ||
        !c(p.footnote)?.includes("both on an attributable basis using Barrick's ownership share") ||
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
    let sum = 0, lines = 0;
    for (let i = 5; i < total; ++i) {
      const value = Number(c(col + i));
      if (c("A" + i) === "Total cash costs") {
        if (value !== sum) throw Error("Check cash costs.");
      } else {
        sum += value;
        lines++;
      }
    }
    const values = { cost: Number(c(col + total)), sold: Number(c(col + (total + 1))),
      printed: Number(c(col + p.rateRow)), tonnesKt: Number(m("H12")), grade: Number(m("H18")),
      recovery: Number(m("H19")), produced: Number(m("H20")), lines };
    if (sum !== values.cost || Object.entries(p.values).some(([k, v]) => values[k as keyof typeof values] !== v))
      throw Error("Workbook values differ from this review.");
    return values;
  };
  return costBridge(inputs(mara[0]), inputs(mara[1]));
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
