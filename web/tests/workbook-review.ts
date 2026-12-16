// DESIGN (bd-504e.6). Exercise the file the reviewer receives. The public
// website build has neither the originals nor a saved assurance report.
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const files = Bun.argv.slice(2);
if (!files.length) throw Error("Supply workbook reviews through 2024Q1–2026Q3");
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
    const index = page.locator("#index button");
    const detail = page.locator("#detail");
    const printSelection = async () => {
      const pdf = await page.pdf({ format: "A4" });
      const printed = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
      assert.equal(printed.exitCode, 0);
      return printed.stdout.toString().replace(/\s+/g, "");
    };
    const report = JSON.parse(await page.locator("#workbooks").textContent() ?? "{}");
    if (/^2024Q[123]$/.test(report.latest)) {
      // E451–E452. Q3 brings the first visible cost tables. None of these cuts has hidden tables.
      const quarter = Number(report.latest.at(-1));
      assert.equal(report.summary.aisc_targets, quarter === 3 ? 425 : 0);
      assert.equal(report.summary.hidden_aisc.instances, 0);
      assert.equal(report.summary.gold_aisc.pairs, 0);
      assert.deepEqual(report.bridges, []);
      assert.equal(await page.locator("#sheets").isVisible(), false);
      assert.equal(await index.count(), [0, 1, 8, 29][quarter]);
      assert.equal(await page.locator(".metrics button[value=iv]").isEnabled(), quarter === 3);
      await index.first().click();
      assert.ok(await detail.locator(".evidence code").count());
      assert.deepEqual(problems, []);
      await page.close();
      console.log(file, width, "early release scope checked offline");
      continue;
    }
    if (/^(2024Q4|2025Q[1-4]|2026Q1)$/.test(report.latest)) {
      // E451–E452 and E877. A same-quarter pair can precede the first two original AISC sheets.
      const quarters = (Number(report.latest.slice(0, 4)) - 2025) * 4 + Number(report.latest.at(-1));
      assert.equal(await page.locator("#gold").isVisible(), quarters > 0);
      assert.equal(await page.locator("#hidden").isVisible(), true);
      if (quarters > 0) {
        await page.click("#gold");
        assert.equal(await index.count(), quarters * 14);
        if (quarters <= 2) {
          assert.equal(report.summary.gold_aisc.refused, quarters * 14);
          assert.match(await detail.innerText(), /FMINE-REF-104[\s\S]*No original cost column/);
          assert.equal(await detail.locator(".effect").count(), 0);
        } else {
          await page.fill("#query", "Veladero 2025Q3");
          assert.equal(await detail.locator(".effect").count(), 8);
        }
        await page.click("#visible");
        assert.equal(await index.count(), report.cases.length);
      }
      assert.deepEqual(problems, []);
      await page.close();
      console.log(file, width, "original cost coverage checked offline");
      continue;
    }
    if (report.selected_rate) {
      assert.equal(await page.locator("#gold").getAttribute("aria-pressed"), "true");
      assert.ok((await detail.innerText()).includes(report.selected_rate));
      assert.equal(await page.locator('#index button[aria-current="true"]').count(), 1);
      await page.click("#visible");
    }
    if (report.selected_hidden) {
      assert.equal(await page.locator("#hidden").getAttribute("aria-pressed"), "true");
      assert.ok((await detail.textContent() ?? "").replaceAll("\n", "").includes(report.selected_hidden));
      await page.click("#visible");
    }
    const scope = await page.locator("#scope").innerText();
    assert.match(scope, /Through 2026Q[23]/);
    const q3 = scope.includes("2026Q3");
    assert.ok(scope.includes(q3 ? "1,685" : "1,565"));
    const count = await index.count();
    if (report.selected_component) {
      const active = report.cases.find((c: { component?: string }) => c.component === report.selected_component);
      assert.ok(active);
      assert.equal(await page.locator('#index button[aria-current="true"]').count(), 1);
      assert.ok((await detail.innerText()).includes(active.subject));
      assert.ok((await detail.textContent() ?? "").includes(active.observations[0].at));
    }
    const linked = q3 ? 29 : 27;
    assert.equal(count, (q3 ? 138 : 120) + linked);
    // E815/E821. The hidden Q4 2023 total and the repeated rate exceptions stay separate.
    await page.fill("#query", "North America 2023Q4 J11");
    assert.equal(await index.count(), 0);
    await page.click("#hidden");
    assert.match(await page.locator("#scope").innerText(), /6 hidden tables · 435 checks · 406 consistent · 10 unpublished/);
    assert.equal(await page.locator(".metrics").isVisible(), false);
    assert.equal(await index.count(), 19);
    await page.selectOption("#category", "iii");
    await index.click();
    assert.match(await detail.innerText(), /North America · 2023 Q4[\s\S]*541[\s\S]*Lines sum to 540 · residual 1/);
    assert.ok((await detail.innerText()).includes("1167 − 280 − 40 + 0 + 0 − 307 = 540 USD million"));
    const excluded = await printSelection();
    for (const ref of ["Excludedfromvisibleresults", "Q42023!J11", "Q42023!J5", "Q42023!J10",
      "Barrick_Q4_2024_AISC.xlsx", "f842696915b7a44d00194e01a3bdf4a76d1e52d0e31c2610a91be70afb4b1b4d"]) {
      assert.ok(excluded.includes(ref), ref);
    }
    assert.doesNotMatch(excluded, /Firstregistered/i);
    await page.selectOption("#category", "iv");
    assert.equal(await index.count(), 18);
    await page.fill("#query", "Carlin 2025 9M");
    assert.equal(await index.count(), 2);
    await page.fill("#query", "Carlin 2025 9M vintage:2026Q1");
    await index.click();
    assert.match(await detail.innerText(), /applying 123\/200/);
    assert.match(await detail.textContent() ?? "", /Barrick_Q1_2026_Mine_Stats\.xlsx/);
    await page.click("#visible");
    assert.equal(await index.count(), count);
    assert.equal(await page.locator("#scope").innerText(), scope);
    assert.equal(await page.locator("#excluded").isVisible(), false);
    assert.match(await page.locator("#method").textContent() ?? "", q3 ?
      /2,289 groups.*24 distinct calculations/ : /2,091 groups.*22 distinct calculations/);
    await page.click(".metrics button[value=linked]");
    assert.equal(await index.count(), linked);
    await page.fill("#query", "Phoenix 2026Q2 QTD!B8");
    await index.click();
    const phoenix = await detail.innerText();
    for (const text of ["36 × 61.5% vs 23", "44 × 61.5% vs 26", "80 × 61.5% vs 49",
      "36.585–38.212 koz", "41.463–43.090 koz", "1700/41", "5300/123"]) assert.ok(phoenix.includes(text), text);
    assert.equal(await detail.locator(".equation .failed").count(), 2);
    assert.equal(await detail.locator(".equation").count(), q3 ? 14 : 8);
    const minePrint = await printSelection();
    for (const text of ["QTD!B8", "YTD!C8", "Minestats1!H31", "Barrick_Q2_2026_Mine_Stats.xlsx",
      "cf0d3f4fea9c96f967c138d0aca549f4ff4f4a233bd2c5946c4035bf96c3df8e"]) assert.ok(minePrint.includes(text), text);
    assert.equal(minePrint.includes("Barrick_Q3_2026_Mine_Stats.xlsx"), q3);
    assert.equal(await detail.locator("details[open]").count(), 0);
    // E113–E114. At s = 123/200, Q3 adds a Carlin floor of 835.5 - 274.5 - 172.5/s
    // and Turquoise Ridge bounds of 251.5/s - 131.5 and 409.5 - 80.5/s.
    for (const [term, ref, early, later, failures] of [
      ["Carlin 2026Q1", "2026Q1:QTD!B5", "[11500/41, 282]", "[11501/41, 282]", 2],
      ["Turquoise Ridge 2026 H1", "2026Q2:YTD!B7", "[34100/123, 34300/123]", "[68251/246, 68537/246]", q3 ? 3 : 2],
    ] as const) {
      await page.fill("#query", term);
      await index.click();
      const option = await detail.locator(".option").innerText();
      assert.ok(option.includes(ref) && option.includes(q3 ? later : early), option);
      assert.equal(await detail.locator(".equation .failed").count(), failures);
    }
    await page.fill("#query", "Turquoise Ridge 2026 9M");
    assert.equal(await index.count(), q3 ? 1 : 0);
    if (q3) {
      assert.match(await detail.innerText(), /Quarter and cumulative totals · 2026 H1, 2026 9M/);
      assert.match(await detail.textContent() ?? "", /281 \+ 131 vs 409/);
    }
    await page.fill("#query", "Nevada 2024Q4");
    assert.equal(await index.count(), 2);
    for (const [year, ref] of [[2024, "QTD!B10"], [2025, "QTD!I9"]] as const) {
      await page.fill("#query", "Nevada 2024Q4 vintage:" + year);
      await index.click();
      assert.match(await detail.innerText(), /2024 and 2025 filings repeat.*[\s\S]*All 20 checks fit separately/);
      assert.equal(await detail.locator(".option").count(), 4);
      assert.equal(await detail.locator(".option strong").count(), 8);
      assert.match(await detail.innerText(), /625\.727–626\.289 koz/);
      assert.ok((await detail.innerText()).includes(ref));
    }
    await page.fill("#query", "Porgera 2024Q2 vintage:2024");
    await index.click();
    assert.match(await detail.innerText(), /47\.5% attributable · applied 24\.5% attributable · W1-DR-01/);
    await page.fill("#query", "Jabal Sayid 2026Q2");
    await index.click();
    assert.match(await detail.innerText(), /11\.000–13\.000 kt/);
    assert.doesNotMatch(await detail.innerText(), /koz/);
    await page.click("#reset");
    assert.equal(await index.count(), count);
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
    const checkEveryFinding = () => index.evaluateAll(buttons => {
      const d = document.querySelector<HTMLElement>("#detail");
      if (!d) throw Error("Missing detail view");
      for (const button of buttons) {
        (button as HTMLButtonElement).click();
        const subject = button.querySelector("b")?.innerText;
        if (!subject || !d.innerText.includes(subject) || button.getAttribute("aria-current") !== "true") {
          throw Error("Stale selection");
        }
        if (d.innerText.includes("State iv") !== !!d.querySelector(".cost")) throw Error("Missing or stale cost range");
        const excluded = document.querySelector("#hidden")?.getAttribute("aria-pressed") === "true";
        if (excluded !== /hidden worksheet/i.test(d.innerText)) throw Error("Mixed worksheet scopes");
        d.querySelectorAll("details").forEach(fold => { fold.open = true; });
        const hashes = [...d.querySelectorAll<HTMLElement>(".evidence code")];
        if (!hashes.length || hashes.some(h => !/^[0-9a-f]{64}$/.test(h.innerText))) throw Error("Missing source");
        if (/undefined|NaN|\[object Object\]/.test(d.innerText)) throw Error("Unreadable evidence");
        if (document.documentElement.scrollWidth > innerWidth) throw Error("Overflow at " + innerWidth);
      }
    });
    await checkEveryFinding();
    await page.click("#hidden");
    assert.equal(await index.count(), 19);
    await checkEveryFinding();
    await page.click("#gold");
    assert.equal(await index.count(), q3 ? 98 : 84);
    const copper = page.locator("#copper");
    assert.match(await copper.locator(":scope > summary").innerText(),
      q3 ? /21 copper comparisons excluded/ : /18 copper comparisons excluded/);
    await copper.locator(":scope > summary").click();
    const zaldivar = copper.locator("details").filter({ hasText: "Zaldívar" });
    await zaldivar.locator("summary").click();
    assert.equal(await zaldivar.locator("code").count(), q3 ? 14 : 12);
    assert.match(await zaldivar.innerText(), /Barrick_Q2_2026_Mine_Stats\.xlsx:Minestats4!A1 · SHA-256 [a-f0-9]{64}/);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    await copper.locator(":scope > summary").click();
    assert.match(await page.locator("#scope").innerText(), q3 ?
      /50 LMDI · 5 by cost line · 43 refused · 112 of 340 effects include zero/ :
      /40 LMDI · 4 by cost line · 40 refused · 92 of 272 effects include zero/);
    await checkEveryFinding();
    await page.fill("#query", "North Mara 2026Q2 M21");
    assert.equal(await index.count(), 1);
    assert.equal(await detail.locator(".effect").count(), 6);
    const north = await detail.innerText();
    for (const text of ["84% ATTRIBUTABLE", "1,292 USD/oz", "2,577 USD/oz", "Printed change +1,285",
      "Gap +12 USD/oz", "Gap +63.49 USD/oz", "+1,233.51 USD/oz", "+51.49 USD/oz", "+1,028.72", "-494.78",
      "-174.22", "cannot establish a cause"]) {
      assert.ok(north.includes(text), text);
    }
    const bridgePrint = await printSelection();
    for (const ref of ["Q22025!P23", "Q22026!M21", "waterfall.lmdi.grade", "Minestats3!", "H18",
      "1cbd6b739a276d64e4752ebbc67c369720ccb8eec16845a4858dccd04fd6d178"]) {
      assert.ok(bridgePrint.includes(ref), ref);
    }
    assert.doesNotMatch(bridgePrint, /Veladero|Zaldívar|Hiddenworksheet/);
    await page.fill("#query", "Veladero 2026Q2");
    assert.equal(await detail.locator(".effect").count(), 8);
    assert.match(await detail.innerText(), /n\/a recovery[\s\S]*Direction uncertain[\s\S]*Sales volume[\s\S]*\+558\.21/);
    await page.fill("#query", "Hemlo 2025Q3 vintage:2024Q3");
    assert.equal(await index.count(), 1);
    assert.match(await detail.innerText(), /FMINE-REF-105[\s\S]*omits the ownership share/);
    assert.doesNotMatch(await detail.innerText(), /Printed change|USD\/oz/);
    await page.fill("#query", "Kibali 2026Q3 L19");
    assert.equal(await index.count(), 0); // The separate COS rate is not an input to this AISC calculation.
    await page.fill("#query", "Kibali 2026Q3 L21");
    assert.equal(await detail.locator(".effect").count(), q3 ? 6 : 0);
    await page.click("#visible");
    assert.equal(await index.count(), count);
    assert.equal(await copper.isVisible(), false);
    assert.equal(await page.locator("#scope").innerText(), scope);
    assert.deepEqual(problems, []);
    await page.close();
    console.log(file, width, count, "visible, 19 excluded,", report.bridges.length, "gold comparisons and print checked offline");
  }
} finally {
  await browser.close();
}
