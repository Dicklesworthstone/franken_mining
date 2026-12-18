// bd-gqu3.8. Exercise the real issuer PDF, native replay and generated offline file.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const [report = "", output = ""] = Bun.argv.slice(2);
if (!report || !output) throw Error("Supply the Taguas assessment PDF and a new output directory");
const root = resolve(import.meta.dir, "../..");
const script = resolve(root, "repro/targets/value_at_delay.py");
const worksheet = resolve(root, "tests/exploration/taguas_2021_pre_tax.toml");
const input = await Bun.file(worksheet).text();
const digest = (file: string) => new Bun.CryptoHasher("sha256").update(readFileSync(file)).digest("hex");
mkdirSync(output);
const file = resolve(output, "review.html");
function generate(out: string, source = worksheet, pdf = report, price = "30") {
  return Bun.spawnSync(["python3", "-IB", script, source, "--report", pdf, "--price", price,
    "--overrun", "20", "--carry", "5", "--delay", "2", "--out", out]);
}
const first = generate(file);
assert.equal(first.exitCode, 0, first.stderr.toString());
const hash = digest(file);
assert.ok(first.stdout.toString().includes(hash));
const other = resolve(output, "second.html");
assert.equal(generate(other).exitCode, 0);
assert.equal(digest(other), hash);
assert.notEqual(generate(file).exitCode, 0);
assert.equal(digest(file), hash);
const bad = resolve(output, "mismatch.toml");
await Bun.write(bad, input.replace('printed_npv = "104"', 'printed_npv = "140"'));
const refused = resolve(output, "refused.html");
for (const [source, pdf, price, why] of [
  [worksheet, worksheet, "30", "PDF SHA-256"],
  [resolve(root, "tests/exploration/developer_npv.toml"), report, "30", "public pre-tax"],
  [bad, report, "30", "native replay refused"],
  [worksheet, report, "-1", "nonnegative"],
  [worksheet, report, "1e3", "nonnegative"],
] as const) {
  const run = generate(refused, source, pdf, price);
  assert.notEqual(run.exitCode, 0);
  assert.ok(run.stderr.toString().includes(why), run.stderr.toString());
  assert.equal(await Bun.file(refused).exists(), false);
}

// Read the final net row directly. The first similarly named line omits royalties and salvage.
const pages = Bun.spawnSync(["pdftotext", "-layout", "-f", "244", "-l", "245", report, "-"]);
assert.equal(pages.exitCode, 0);
const source = pages.stdout.toString().replace(/[ \t]+/g, " ");
assert.match(source, /NPV @ 8% \(Pre-Tax\) 104 M/);
const rows = source.match(/Pre-tax net cash flow \$.*$/gim) ?? [];
assert.equal(rows.length, 2);
const final = rows.at(-1);
assert.ok(final);
const amounts = final.trim().split(" ").slice(-13).map(x => Number(x.replace(/[$,]/g, "")) / 1000);
assert.deepEqual(amounts, [...input.matchAll(/^amount = "(.+)"$/gm)].map(m => Number(m[1])));
assert.deepEqual(amounts.slice(-2), [-2.275, -2.275]);
// Independent direct annual discounting (USD millions), including intervening idle years.
function pv(delay: number, rounding: number) {
  const [initial, ...later] = amounts;
  assert.ok(initial !== undefined && initial < 0);
  let result = -30 + (initial + rounding - 20) / 1.08;
  for (let y = 1; y <= delay; y++) result -= 5 / 1.08 ** (1 + y);
  for (const [i, value] of later.entries()) result += (value + rounding) / 1.08 ** (2 + i + delay);
  return result;
}
function interval(f: (h: number) => number) {
  return [Math.floor(f(-0.0005) * 1000) / 1000, Math.ceil(f(0.0005) * 1000) / 1000]
    .join(" to ").replaceAll("-", "−");
}

const browser = await chromium.launch({ channel: "chrome", headless: true });
try {
  const page = await browser.newPage({ offline: true, userAgent: "OpenAI File Downloader, XaiImageApiFetch/1.0" });
  page.setDefaultTimeout(5000);
  const problems: string[] = [];
  page.on("pageerror", e => problems.push(e.message));
  page.on("request", r => { if (!r.url().startsWith("file:")) problems.push(r.url()); });
  await page.goto(Bun.pathToFileURL(file).href);
  const text = (id: string) => page.locator("#" + id).innerText();
  assert.equal(await text("net"), "9.168 to 9.176");
  assert.match(await text("switch"), /through 2 years.*negative with 3 years/);
  assert.equal(await page.locator("#rows tr").count(), 11);
  for (let y = 0; y <= 10; y++) {
    await page.locator("#rows button").nth(y).click();
    assert.equal(await text("net"), interval(h => pv(y, h)));
    assert.equal(await text("ceiling"), interval(h => pv(y, h) + 30));
    assert.equal(await text("room"), interval(h => pv(y, h) * 1.08));
    if (y < 10) assert.ok((await text("marginal")).includes(interval(h => pv(y, h) - pv(y + 1, h))));
    else assert.equal(await text("marginal"), "");
  }
  await page.selectOption("#delay", "3");
  await page.locator("#sources summary").click();
  for (const width of [320, 375, 1240]) {
    await page.setViewportSize({ width, height: 830 });
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width);
  }
  assert.equal(await page.locator("#flows tr").count(), 13);
  await page.locator("#sources summary").click();
  const pdf = await page.pdf({ format: "A4" });
  const printed = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
  assert.equal(printed.exitCode, 0);
  const compact = printed.stdout.toString().replace(/\s+/g, "");
  for (const item of ["Delay3yr", "−11.322to−11.315", "Year12", digest(report), digest(worksheet)])
    assert.ok(compact.includes(item), item);
  await page.click("#reset");
  assert.equal(await text("net"), "103.717 to 103.726");
  assert.match(await text("switch"), /through 6 years.*negative with 7 years/);
  await page.fill("#price", "103.717629");
  assert.match(await text("status"), /covers/);
  await page.fill("#price", "103.717630");
  assert.match(await text("status"), /unresolved/);
  await page.fill("#price", "104");
  assert.match(await text("switch"), /negative even without/);
  for (const invalid of ["-1", "1e8", "", "1.0000001", "NaN"]) {
    await page.fill("#carry", invalid);
    assert.equal(await page.locator("#analysis").isVisible(), false);
    assert.match(await text("error"), /nonnegative/);
  }
  await page.click("#reset");
  assert.equal(await page.locator("#analysis").isVisible(), true);
  assert.deepEqual(problems, []);
  console.log("E876 · 13 cash flows, 11 delays, 10 marginal costs, dollar boundary, offline, print and refusals passed");
} finally {
  await browser.close();
}
