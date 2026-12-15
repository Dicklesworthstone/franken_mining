// DESIGN (bd-230t.5). Run directly with the registered originals and FMINE_BIN.
import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const output = Bun.argv[2] ?? "";
if (!output) throw Error("Supply a new directory for the dated guidance reviews");
mkdirSync(output);

async function generate(site: string, metric: string, quarter = "2026Q3", date = "2026-11-09", refusal?: RegExp) {
  const path = resolve(output, [site, metric, quarter, date].join("-") + ".html");
  const child = Bun.spawn(["python3", "-IB", resolve(import.meta.dir, "../../repro/barrick/guidance_review.py"),
    "--site", site, "--metric", metric, "--through", quarter, "--as-of", date, "--out", path],
    { stdout: "pipe", stderr: "pipe" });
  const [exit, out, err] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
  if (refusal) {
    assert.notEqual(exit, 0);
    assert.match(err, refusal);
    assert.equal(await Bun.file(path).exists(), false);
  } else {
    assert.equal(exit, 0, err);
    const bytes = await Bun.file(path).bytes();
    assert.equal(new Bun.CryptoHasher("sha256").update(bytes).digest("hex"), JSON.parse(out).sha256);
  }
  return path;
}

await Promise.all([
  generate("north-mara", "aisc", "2026Q3", "2026-11-08", /FMINE-REF-201/),
  generate("north-mara", "aisc", "2026Q2", "2026-11-09", /guidance postdates 2026Q2 results.*2026-08-10/),
]);
const [half, gold, copper, match] = await Promise.all([
  generate("north-mara", "aisc", "2026Q2", "2026-08-10"), generate("north-mara", "aisc"),
  generate("lumwana", "c1"), generate("cortez", "aisc"),
]);
assert.doesNotMatch(await Bun.file(half).text(), /Barrick_Q3_2026|2026-11-09/);
const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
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
