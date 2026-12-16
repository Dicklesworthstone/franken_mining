import { afterAll, beforeAll, expect, test } from "bun:test";
import { resolve } from "node:path";
import { chromium, type Browser, type Page } from "playwright-core";
import { originals } from "../src/originals";

// DESIGN. Exercise the exact file about to ship. A fresh context per test keeps
// previous file selections, print state and form history out of the next case.
const artifact = resolve(process.env.OUT_DIR || "out", "mine-review.html");
let browser: Browser;
beforeAll(async () => {
  if (!(await Bun.file(artifact).exists())) throw Error(`Build the site before testing ${artifact}`);
  browser = await chromium.launch({ channel: "chrome", headless: true });
});
afterAll(async () => { await browser?.close(); });

async function offline(check: (page: Page) => Promise<void>) {
  const page = await browser.newPage({
    offline: true, userAgent: "OpenAI File Downloader, XaiImageApiFetch/1.0",
  });
  const problems: string[] = [];
  page.on("pageerror", (error) => problems.push(error.message));
  page.on("request", (req) => { if (/^https?:/.test(req.url())) problems.push(req.url()); });
  page.setDefaultTimeout(5000);
  try {
    await page.goto(Bun.pathToFileURL(artifact).href);
    await page.locator(".review.interactive").waitFor();
    expect(await page.locator("script[src]").count()).toBe(0);
    await check(page);
    expect(problems).toEqual([]);
  } finally {
    await page.close();
  }
}

test("offline Kibali review checks seven original pairs and rejects substitutions", async () => {
  await offline(originals);
}, 30000);

test("the downloaded gold review separates offsets and pack errors on screen and paper", async () => {
  await offline(async page => {
    const period = page.getByLabel("Inspect a quarter");
    const current = page.locator("#gold-results [data-period]:visible");
    expect(await current.innerText()).toContain("−180 kg");
    expect(await current.innerText()).toContain("Offsetting deviations");
    expect(await current.innerText()).toContain("All three reported ratios reproduce");
    await page.setViewportSize({ width: 320, height: 800 });
    await period.selectOption("2025Q1");
    expect(await current.innerText()).toContain("Mill feed balances");
    expect(await current.innerText()).toContain("F2 mismatch");
    expect(await current.locator("td").nth(1).evaluate(el => getComputedStyle(el, "::before").content)).toBe('"Reported"');
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    await page.locator("#gold summary").click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.locator("#gold-download").click()]);
    const actual = await Bun.file(await download.path()).text();
    expect(actual).toBe(await Bun.file(resolve(import.meta.dir, "../../tests/recon/gold_pack.toml")).text());
    await page.emulateMedia({ media: "print" });
    expect(await current.innerText()).toContain("2025Q1");
    expect(await current.innerText()).not.toContain("2024Q1");
    expect(await period.isVisible()).toBeFalse();
  });
}, 15000);

test("offline forecast follows the selected mine and clears invalid print results", async () => {
  await offline(async (page) => {
    // FACT. forecasts/q1-2027/forecasts.csv. Score = width + 10 times distance outside.
    const input = page.locator("#outcome");
    const score = page.locator("#score");
    const printed = page.locator("#print-score");
    expect(await page.locator("#forecast").innerText()).toContain("uncalibrated");
    await input.fill("214.139639");
    expect(await score.innerText()).toBe("Inside the range · Score 122.356043 koz");
    await input.fill("214.139638");
    expect(await score.innerText()).toBe("Outside the range · Score 122.356053 koz");
    await page.locator("#site").selectOption({ label: "Pueblo Viejo" });
    expect(await score.innerText()).toBe("Inside the range · Score 103.364997 koz");
    await page.emulateMedia({ media: "print" });
    expect(await printed.isVisible()).toBeTrue();
    expect(await printed.innerText()).toBe("Hypothetical · Pueblo Viejo at 214.139638 koz · Inside the range · Score 103.364997 koz");
    await page.emulateMedia({ media: "screen" });
    await input.fill("214.1396381");
    expect(await score.innerText()).toContain("up to six decimal places");
    await page.emulateMedia({ media: "print" });
    expect(await printed.textContent()).toBe("");
    expect(await printed.isVisible()).toBeFalse();
    await page.emulateMedia({ media: "screen" });
    await input.fill("0");
    expect(await score.innerText()).toBe("Outside the range · Score 1310.864997 koz");
  });
}, 15000);
