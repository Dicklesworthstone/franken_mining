// DESIGN (bd-504e.6). Exercise the file the reviewer receives. The public
// website build has neither the originals nor a saved assurance report.
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const files = Bun.argv.slice(2);
if (!files.length) throw Error("Supply one or more 2026Q2 or 2026Q3 workbook reviews");
const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
  for (const file of files) for (const width of [1366, 375, 320]) {
    const page = await browser.newPage({
      offline: true, viewport: { width, height: 900 },
      userAgent: "OpenAI File Downloader, XaiImageApiFetch/1.0",
    });
    page.setDefaultTimeout(5000);
    const problems: string[] = [];
    page.on("pageerror", e => problems.push(e.message));
    page.on("request", r => { if (!r.url().startsWith("file:")) problems.push(r.url()); });
    await page.goto(Bun.pathToFileURL(resolve(file)).href);
    const scope = await page.locator("#scope").innerText();
    assert.match(scope, /Through 2026Q[23]/);
    const q3 = scope.includes("2026Q3");
    assert.ok(scope.includes(q3 ? "1,685" : "1,565"));
    const index = page.locator("#index button");
    const detail = page.locator("#detail");
    const printSelection = async () => {
      const pdf = await page.pdf({ format: "A4" });
      const printed = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
      assert.equal(printed.exitCode, 0);
      return printed.stdout.toString().replace(/\s+/g, "");
    };
    const count = await index.count();
    assert.equal(count, q3 ? 138 : 120);
    // E474. Both releases must remain accessible, even with the same observation period.
    await page.fill("#query", "Total Gold 2024Q1 AISC");
    assert.equal(await index.count(), 1);
    const gold = await detail.innerText();
    for (const value of ["1479", "1474", "QTD!G23", "QTD!N22", "-5 USD/oz"]) assert.ok(gold.includes(value), value);
    await page.fill("#query", "Kibali O11");
    await page.selectOption("#category", "iii");
    await index.click();
    assert.match(await detail.innerText(), /residual -2/);
    assert.match(await detail.innerText(), /Reversing the sign of O7 would close the gap/);
    assert.equal(await detail.locator(".reading").count(), 2);
    // Print the selected calculation and every citation without changing the screen selection.
    const text = await printSelection();
    for (const ref of ["O5", "O11", "signofO7", "Barrick_Q2_2025_AISC.xlsx", "Barrick_Q3_2024_AISC.xlsx",
      "d063ea7c1cd667a6db9c9de1b3aa4cb0ff2dba4a8cb24f6ce889e56af2fd0ef7"]) assert.ok(text.includes(ref), ref);
    assert.doesNotMatch(text, /TotalGold/);
    assert.equal(await detail.locator("details[open]").count(), 0);
    await page.fill("#query", "Porgera 2024Q2");
    assert.match(await detail.innerText(), /No single line closes the gap/);
    await page.click("#reset");
    await page.selectOption("#category", "iv");
    assert.equal(await index.count(), q3 ? 61 : 57);
    // E691. A period is distinct from the release reprinting earlier numbers.
    await page.fill("#query", "Veladero vintage:2025Q4");
    assert.ok(await index.count() > 1);
    await page.fill("#query", "Veladero 2025Q4 J21");
    assert.equal(await index.count(), 1);
    assert.equal(await detail.locator(".cost").count(), 1);
    const veladero = await detail.innerText();
    for (const value of ["1526", "State iv", "73.887", "43.563–44.248 koz", "47 koz",
      "70.935–72.509 USD million", "43.591–44.137 koz", "E691, E836"]) assert.ok(veladero.includes(value), value);
    const costPrint = await printSelection();
    for (const ref of ["4581/62", "E691,E836", "J5", "J10", "J17", "J18", "J19", "J20", "J21",
      "43.563", "44.248", "Barrick_Q1_2026_AISC.xlsx", "Barrick_Q4_2025_AISC.xlsx"]) {
      assert.ok(costPrint.includes(ref), ref);
    }
    assert.doesNotMatch(costPrint, /Kibali|vintage:2025Q4/);
    assert.equal(await detail.locator("details[open]").count(), 0);
    await page.fill("#query", "Carlin 2023Q3");
    assert.match(await detail.innerText(), /Share unprinted in this cost table[\s\S]*61\.5% attributable from the cited Mine Stats label/);
    assert.match(await detail.textContent() ?? "", /Carlin \(61\.5%\)[\s\S]*Barrick_Q3_2024_Mine_Stats\.xlsx/);
    await page.fill("#query", "North Mara 2026Q2");
    assert.match(await detail.innerText(), /applying 21\/25[\s\S]*35\.761–36\.082 koz/);
    await page.fill("#query", "Latin America 2024Q1");
    assert.match(await detail.innerText(), /1466\.782–1469\.566[\s\S]*Pueblo Viejo, Veladero[\s\S]*Porgera/);
    assert.equal(await detail.locator(".bounds").count(), 0);
    await page.fill("#query", "No matching site");
    assert.match(await detail.innerText(), /No matching/);
    await page.click("#reset");
    await page.click(".metrics button[value=token]");
    await page.selectOption("#site", "Porgera");
    assert.match(await detail.innerText(), /—[\s\S]*n\/a/);
    await page.selectOption("#category", "registered_basis_correction");
    assert.match(await detail.innerText(), /24\.5%[\s\S]*47\.5%/);
    assert.doesNotMatch(await detail.innerText(), /Printed change/);
    await page.click("#reset");
    await page.selectOption("#category", "region_map");
    assert.match(await detail.innerText(), /Pueblo Viejo[\s\S]*A33/);
    await page.selectOption("#category", "ii");
    assert.match(await detail.innerText(), /E816/);
    await page.click("#reset");
    assert.equal(await index.count(), count);
    await index.evaluateAll(buttons => {
      const d = document.querySelector<HTMLElement>("#detail");
      if (!d) throw Error("Missing detail view");
      for (const button of buttons) {
        (button as HTMLButtonElement).click();
        const subject = button.querySelector("b")?.innerText;
        if (!subject || !d.innerText.includes(subject) || button.getAttribute("aria-current") !== "true") {
          throw Error("Stale selection");
        }
        if (d.innerText.includes("State iv") !== !!d.querySelector(".cost")) throw Error("Missing or stale cost range");
        d.querySelectorAll("details").forEach(fold => { fold.open = true; });
        const hashes = [...d.querySelectorAll<HTMLElement>(".evidence code")];
        if (!hashes.length || hashes.some(h => !/^[0-9a-f]{64}$/.test(h.innerText))) throw Error("Missing source");
        if (/undefined|NaN|\[object Object\]/.test(d.innerText)) throw Error("Unreadable evidence");
        if (document.documentElement.scrollWidth > innerWidth) throw Error("Overflow at " + innerWidth);
      }
    });
    assert.deepEqual(problems, []);
    await page.close();
    console.log(file, width, count, "findings and selected print checked offline");
  }
} finally {
  await browser.close();
}
