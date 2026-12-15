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
