// DESIGN (bd-230t.5, bd-230t.6). Run directly with the registered originals and FMINE_BIN.
import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const output = Bun.argv[2] ?? "";
if (!output) throw Error("Supply a new directory for the dated guidance reviews");
mkdirSync(output);

async function generate(site: string | string[], metric: string, quarter = "2026Q3", date = "2026-11-09", refusal?: RegExp) {
  const sites = Array.isArray(site) ? site : [site];
  const path = resolve(output, [...sites, metric, quarter, date].join("-") + ".html");
  const child = Bun.spawn(["python3", "-IB", resolve(import.meta.dir, "../../repro/barrick/guidance_review.py"),
    ...sites.flatMap(s => ["--site", s]), "--metric", metric, "--through", quarter, "--as-of", date, "--out", path],
    { stdout: "pipe", stderr: "pipe" });
  const [exit, out, err] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
  if (refusal) {
    assert.notEqual(exit, 0);
    assert.match(err, refusal);
    assert.equal(await Bun.file(path).exists(), false);
  } else {
    assert.equal(exit, 0, err);
    const bytes = await Bun.file(path).bytes();
    let receipt;
    try {
      receipt = JSON.parse(out);
    } catch (cause) {
      throw Error("Invalid review receipt for " + path, { cause });
    }
    assert.equal(new Bun.CryptoHasher("sha256").update(bytes).digest("hex"), receipt.sha256);
    assert.equal(receipt.metric, metric);
    assert.equal(receipt.through, quarter);
    if (sites.length === 1) assert.equal(receipt.site, sites[0]);
    else assert.deepEqual([...receipt.included, ...receipt.missing].sort(), [...sites].sort());
  }
  return path;
}

await Promise.all([
  generate("north-mara", "aisc", "2026Q3", "2026-11-08", /FMINE-REF-201/),
  generate("north-mara", "aisc", "2026Q2", "2026-11-09", /guidance postdates 2026Q2 results.*2026-08-10/),
  generate(["cortez", "cortez"], "aisc", undefined, undefined, /distinct lowercase/),
  generate(["north-mara", "cortez"], "aisc", "2026Q3", "2026-11-08", /No comparable sites.*FMINE-REF-201/),
]);
const [half, gold, copper, match] = await Promise.all([
  generate("north-mara", "aisc", "2026Q2", "2026-08-10"), generate("north-mara", "aisc"),
  generate("lumwana", "c1"), generate("cortez", "aisc"),
]);
const [pressure, c1, tcc] = await Promise.all([
  generate(["cortez", "hemlo", "lumwana", "loulo-gounkoto", "north-mara"], "aisc"),
  generate(["zaldivar", "lumwana"], "c1"),
  generate(["bulyanhulu", "north-mara"], "tcc"),
]);
assert.doesNotMatch(await Bun.file(half).text(), /Barrick_Q3_2026|2026-11-09/);
const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
  for (const file of [pressure, c1, tcc]) for (const width of [1366, 320]) {
    const page = await browser.newPage({ offline: true, viewport: { width, height: 920 } });
    page.setDefaultTimeout(5000);
    const errors: string[] = [];
    page.on("pageerror", e => errors.push(e.message));
    page.on("request", r => { if (!r.url().startsWith("file:")) errors.push(r.url()); });
    await page.goto(Bun.pathToFileURL(file).href);
    const read = (id: string) => page.locator("#" + id).innerText();
    const original = await read("sites");
    const history = await read("history");
    if (file === pressure) {
      // MD&A p.10, Q3 2026 YTD!D18/G18, prior Q4 and Q3 YTD!D19.
      // (2521 ± .5 - 1680) × (111 ± .5 + 246 ± .5 - 190 ± .5) / 1000.
      assert.match(original, /North Mara[\s\S]*84% attributable[\s\S]*139\.102 to 141\.793[\s\S]*Lumwana[\s\S]*111\.151 to 116\.752[\s\S]*Cortez/);
      assert.match(await read("scope"), /3 of 5/);
      assert.match(await read("missing"), /hemlo.*FMINE-REF-201[\s\S]*loulo-gounkoto.*FMINE-REF-208/);
      assert.equal(await read("gap"), "139.102 to 141.793");
      for (const [input, value] of [["volume", "0"], ["volume", "-1"], ["budget", "1e6"], ["budget", "0.0000001"]] as const) {
        await page.fill("#" + input, value);
        assert.ok(await page.locator("#outcome").isHidden());
        assert.equal(await page.getAttribute("#" + input, "aria-invalid"), "true");
        await page.click("#reset");
      }
      await page.fill("#volume", "56");
      await page.fill("#budget", "0.25275");
      assert.equal(await read("gap"), "−0.952 to 0");
      assert.match(await read("decision"), /At or below/);
      // One dollar more changes the result before the printed limit visibly changes.
      await page.fill("#budget", "0.252751");
      assert.match(await read("decision"), /unresolved/);
      await page.fill("#volume", "55");
      await page.fill("#budget", "0");
      assert.match(await read("decision"), /Above.*net credits/);
      assert.match(await read("threshold"), /55\.282 koz.*55\.85 koz/);
      await page.fill("#budget", "-2");
      assert.match(await read("decision"), /At or below/);
      assert.equal(await read("history"), history);
      await page.getByRole("button", { name: "Cortez" }).click();
      assert.equal(await page.inputValue("#volume"), "");
      assert.equal(await page.inputValue("#budget"), "");
      assert.match(await read("history"), /1 of 8 historical sequences matched/);
      await page.selectOption("#site", "lumwana");
      assert.match(await read("volume-label"), /million lb/);
      assert.equal(await read("gap"), "111.151 to 116.752");
    } else if (file === c1) {
      await page.fill("#volume", "100");
      await page.fill("#budget", "172");
      assert.equal(await read("allowance"), "170.69 to 173.557");
      assert.equal(await read("gap"), "−1.557 to 1.31");
      assert.equal(await read("annual"), "2.295 to 2.304");
      assert.match(await read("threshold"), /99\.323 million lb.*100\.57 million lb/);
    } else {
      assert.equal(await read("gap"), "104.844 to 106.914");
      assert.match(original, /Bulyanhulu[\s\S]*Within ceiling/);
    }
    assert.equal(await read("sites"), original);
    await page.locator("#sources summary").first().click();
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    const print = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    assert.equal(print.exitCode, 0);
    const pdf = print.stdout.toString().replace(/\s+/g, "");
    assert.ok(pdf.includes("Barrick_Q3_2026_Mine_Stats.xlsx"));
    assert.match(pdf, /SHA-256[a-f0-9]{64}/);
    if (file === c1) assert.match(pdf, /100millionlbwithfixedspendof172USDmillion/);
    assert.equal(await page.locator("details[open]").count(), 1);
    assert.deepEqual(errors, []);
    await page.close();
    console.log(file, width, "offline pressure, budget and PDF passed");
  }
  for (const file of [half, gold, copper, match]) for (const width of [1366, 375, 320]) {
    const page = await browser.newPage({ offline: true, viewport: { width, height: 900 },
      userAgent: "OpenAI File Downloader, XaiImageApiFetch/1.0" });
    const errors: string[] = [];
    page.setDefaultTimeout(5000);
    page.on("pageerror", e => errors.push(e.message));
    page.on("request", r => { if (!r.url().startsWith("file:")) errors.push(r.url()); });
    await page.goto(Bun.pathToFileURL(file).href);
    const text = await page.locator("body").innerText();
    assert.doesNotMatch(text, /undefined|NaN|\bnull\b|\[object Object\]/);
    assert.match(text, /T3 · Production only · FMINE-REF-201/);
    const original = await page.locator("#windows").innerText();
    const limit = page.locator("#limit");
    if (file === half) {
      assert.match(text, /200 to 230 koz[\s\S]*131\.5 to 162\.5[\s\S]*68 koz/);
      assert.equal(await page.locator("#path tbody tr").count(), 2);
    } else if (file === gold) {
      assert.match(text, /94\.5 to 125\.5[\s\S]*−28\.068 to 2\.885[\s\S]*at least 4 koz/);
      assert.match(text, /0 joint matches across 8 tested sequences/);
      assert.match(original, /Outside · production and cost or sales/);
      assert.match(text, /84% attributable/);
      assert.match(await page.locator("#threshold").innerText(), /55\.282 to 55\.85 koz sold/);
      assert.match(text, /Unavailable[\s\S]*1333/);
      assert.equal(await page.locator("#annual tbody tr").count(), 6);
      const baseline = await limit.innerText();
      for (const invalid of ["0", "-1", "0.0000001", "1e6"]) {
        await page.fill("#volume", invalid);
        assert.match(await limit.innerText(), /Enter positive sales/);
      }
      await page.click("#reset");
      assert.equal(await limit.innerText(), baseline);
      await page.fill("#volume", "55");
      assert.match(await limit.innerText(), /−1\.428 to −0\.475 USD million[\s\S]*Net credits required/);
      await page.fill("#volume", "55.5");
      assert.match(await limit.innerText(), /−0\.588 to 0\.365 USD million[\s\S]*Rounding affects/);
      await page.fill("#volume", "56");
      assert.match(await limit.innerText(), /0\.252 to 1\.205 USD million[\s\S]*4\.513 to 21\.514 USD\/oz/);
    } else if (file === copper) {
      assert.match(text, /100% basis/);
      assert.match(await page.locator("#threshold").innerText(), /24\.54 to 25\.787 million lb sold/);
      assert.match(text, /130 to 150 kt[\s\S]*21\.5 to 42\.5/);
      await page.fill("#volume", "100");
      assert.match(await limit.innerText(), /100 million lb[\s\S]*170\.69 to 173\.557 USD million[\s\S]*1\.706 to 1\.736 USD\/lb/);
    } else {
      assert.match(original, /1 joint match across 8 tested sequences/);
      assert.match(await page.locator("#windows tr.match").innerText(), /2025Q4[\s\S]*449 koz/);
    }
    assert.equal(await page.locator("#windows").innerText(), original);
    await page.locator("#evidence summary").click();
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await page.locator("#evidence summary").click();
    const print = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    assert.equal(print.exitCode, 0);
    const pdf = print.stdout.toString().replace(/\s+/g, "");
    assert.match(pdf, /SHA-256[a-f0-9]{64}/);
    assert.ok(pdf.includes(file === half ? "Barrick_Q2_2026_Mine_Stats.xlsx" : "Barrick_Q3_2026_Mine_Stats.xlsx"));
    if (file === gold) assert.match(pdf, /55\.282to55\.85koz[\s\S]*56koz[\s\S]*0\.252to1\.205/);
    assert.equal(await page.locator("details[open]").count(), 0);
    assert.deepEqual(errors, []);
    await page.close();
    console.log(file, width, "offline guidance and PDF passed");
  }
} finally {
  await browser.close();
}
