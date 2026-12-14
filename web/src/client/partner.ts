import { strFromU8, unzipSync } from "fflate";

// Only called after both files match the registered SHA-256 and byte count.
// The period comes from the digest. The labels guard against confusing production with sales.
export function compare(book: ArrayBuffer, filing: ArrayBuffer, row: number, table: number) {
  const xml = unzipSync(new Uint8Array(book), {
    filter: (f) => ["xl/workbook.xml", "xl/sharedStrings.xml", "xl/worksheets/sheet1.xml"].includes(f.name),
  });
  const read = (name: string) => {
    const bytes = xml[`xl/${name}.xml`];
    if (!bytes) throw Error("Missing workbook part");
    return new DOMParser().parseFromString(strFromU8(bytes), "application/xml");
  };
  const strings = [...read("sharedStrings").querySelectorAll("si")];
  const sheet = read("worksheets/sheet1");
  const cell = (ref: string) => {
    const c = sheet.querySelector(`c[r="${ref}"]`);
    const v = c?.querySelector("v")?.textContent?.trim();
    if (!c || !v) throw Error("Missing cell");
    return c.getAttribute("t") === "s" ? strings[Number(v)]?.textContent?.trim() : v;
  };
  const left = cell(`C${row}`);
  if (read("workbook").querySelector("sheet")?.getAttribute("name") !== "QTD" ||
      cell("C4") !== "Gold produced (000s ozs attributable share)" ||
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
