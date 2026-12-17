/**
 * Drives a running site in Chrome: every figure mounts, the controls change what they should, search and the palette
 * work, nothing overflows on a phone, and every share card is an image of the size it claims.
 *
 *   bun run smoke                                  # the local preview
 *   bun run smoke https://frankenmining.com        # a deployment
 */
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { chromium, type Page } from "playwright-core";
import { originals } from "./originals";

const base = new URL(process.argv[2] ?? "http://localhost:8787").origin;
const userAgent = "OpenAI File Downloader, XaiImageApiFetch/1.0";
const browser = await chromium.launch({
  channel: "chrome",
  headless: true,
  args: ["--use-gl=angle", "--use-angle=metal", "--enable-gpu", "--ignore-gpu-blocklist"],
});
const errors: string[] = [];
const watch = (page: Page) => {
  page.on("pageerror", (e) => errors.push(`${page.url()}: ${e.message}`));
  page.on("response", (r) => {
    if (r.status() >= 400 && !r.url().endsWith("/no-such-page/")) errors.push(`${r.status()} ${r.url()}`);
  });
  return page;
};
const overflow = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth - innerWidth);

try {
  const page = watch(await browser.newPage({ userAgent, baseURL: base, viewport: { width: 1440, height: 900 } }));

  /* The hero: live, its tallies are numbers, and its labels follow the desk they are read from. */
  await page.goto("/");
  await page.locator("#fig-hero[data-live]").waitFor({ timeout: 20_000 });
  const loads = Number((await page.locator("#fig-hero [data-n=loads]").innerText()).replace(/\D/g, ""));
  assert(loads > 0, `The hero counts ${loads} loads`);
  await page.locator("#fig-hero [data-seg=lens] button", { hasText: "AI agent" }).click();
  await page.locator("#fig-hero .label3d", { hasText: "FMINE-REF-108" }).waitFor({ timeout: 5_000 });
  await page.locator("#fig-hero [data-seg=lens] button", { hasText: "CFO" }).click();
  await page.locator("#fig-hero .label3d", { hasText: "not a reserve" }).waitFor({ timeout: 5_000 });

  /* Every figure mounts when it comes on screen, without an error. */
  // Drawn by the server, with nothing to run.
  const still: string[] = [];
  const ids = (await page.locator("[data-fig]").evaluateAll((all) => all.map((e) => [e.id, (e as HTMLElement).dataset.fig!])))
    .filter(([, fig]) => !still.includes(fig!))
    .map(([id]) => id!);
  assert.equal(ids.length, 20);
  for (const id of ids) {
    await page.evaluate((x) => document.getElementById(x)!.scrollIntoView({ block: "center", behavior: "instant" }), id);
    await page.locator(`#${id}[data-ready]`).waitFor({ timeout: 20_000 }).catch(() => {
      throw Error(`${id} did not mount`);
    });
  }

  assert.equal(new URL(page.url()).pathname, "/");

  // Only the chrome is fixed to the window.
  const fixed = await page.evaluate(() =>
    [...document.querySelectorAll("main *")].filter((e) => getComputedStyle(e).position === "fixed").map((e) => e.className),
  );
  assert.deepEqual(fixed, []);

  // An output is labelable, so a slider inside the same label needs its own name.
  const unnamed = await page.evaluate(() =>
    [...document.querySelectorAll("input")].filter((e) => !e.getAttribute("aria-label") && !e.labels?.length).length,
  );
  assert.equal(unnamed, 0, "Unnamed controls");

  /* The palette, from the keyboard. */
  await page.keyboard.press("/");
  const palette = page.locator("dialog.palette[open]");
  await palette.waitFor();
  await page.keyboard.type("Touchstone");
  await palette.locator('[role="option"]').first().waitFor({ timeout: 20_000 });
  await page.keyboard.press("Escape");
  await palette.waitFor({ state: "hidden" });

  await page.locator(".field-review a[href='/review/#ownership']").click();
  await page.locator(".review.interactive").waitFor();
  assert.equal(new URL(page.url()).hash, "#ownership");
  const check = page.locator("#ownership-result");
  assert.match(await check.innerText(), /Hold the subtotal.*50% to 60%/s);
  await page.getByRole("button", { name: "Original submission", exact: true }).click();
  assert.match(await check.innerText(), /\$10\.00007.*\$3,000\.02 over 300 oz sold/s);
  await page.goBack();
  await page.locator(".field-review a[href='/review/#study']").click();
  await page.locator(".review.interactive").waitFor();
  assert.equal(new URL(page.url()).hash, "#study");
  await page.locator("#study-above").click();
  assert.match(await page.locator("#study-result").innerText(), /Act now.*\$1 difference.*passes the 10% limit/s);
  await page.goBack();
  await page.locator(".field-review a[href='/review/#north-mara']").click();
  await page.locator(".review.interactive").waitFor();
  assert.equal(new URL(page.url()).hash, "#north-mara");
  assert.equal(await page.locator("#north-mara input[type=file]").count(), 0);
  assert.match(await page.locator("#cost-sales").innerText(), /35,761–36,082.*36,500–37,500.*do not overlap/s);
  await page.locator("#cost-filed").click();
  assert.match(await page.locator("#cost-trial").innerText(), /published grade/);
  await page.locator("#cost-higher").click();
  assert.match(await page.locator("#cost-trial").innerText(), /174\.22.*1,233\.51/);
  await page.locator('#north-mara a[href="#cost-evidence"]').click();
  assert.equal(await page.locator("#cost-evidence details").count(), 18);
  await page.locator("#cost-evidence .exception summary").click();
  assert.match(await page.locator("#cost-evidence .exception").innerText(), /117m.*84%.*2,736.*QTD!A19/s);
  await page.goBack();
  assert.equal(new URL(page.url()).hash, "#north-mara");
  await page.goBack();

  // The two digests are the actual worksheets replayed by recon run.
  await page.locator(".field-review a[href='/review/#gold']").click();
  await page.locator(".review.interactive").waitFor();
  assert.equal(new URL(page.url()).hash, "#gold");
  assert.equal(await page.locator("#gold input[type=file]").count(), 0);
  assert.equal(await page.locator("#stream-site, #stream-id, #stream-start").count(), 0);
  assert.equal(await page.getByRole("link", { name: "Check a coded stream offline" }).getAttribute("href"), "/mine-review.html");
  await page.getByRole("button", { name: "Compare sample files" }).click();
  const status = page.locator("#pair-status");
  await status.filter({ hasText: "23/24" }).waitFor();
  assert.match(await page.locator("#pair-action").innerText(), /G5.*98%.*100%/);
  assert((await page.locator("#pair-digests").innerText()).includes("ac0f7af2dd3eb016f08986da872eb6d90550f9ce44c73a296c0d328a8d07d31c"));
  await page.getByRole("button", { name: "Try sample G5 at 100%" }).click();
  await status.filter({ hasText: "24/24" }).waitFor();
  assert.match(await status.innerText(), /3 of 8 quarters flagged/);
  assert((await page.locator("#pair-digests").innerText()).includes("feb3ae07e8d06d27fb169348441ce9a3fc4c4009d53f733caeaacdfba3abc942"));
  assert.match(await page.locator("#pair-result").innerText(), /−180 kg/);
  assert.match(await page.locator("#pair-summary").innerText(), /0\/40 balance values and 1\/24 reported ratios changed/);
  assert.match(await page.locator("#pair-edits").innerText(), /2025Q1.*G5 98% → G5 100%/);
  await page.locator("#pair-change").click();
  assert.match(await page.locator("#pair-result").innerText(), /All three reported ratios reproduce/);
  await page.getByRole("button", { name: "Check next close" }).click();
  await status.filter({ hasText: "25/27" }).waitFor();
  assert.match(await page.locator("#pair-summary").innerText(), /Against corrected sample.*1 newly flagged.*Added 2026Q1/);
  assert.match(await page.locator("#pair-edits").innerText(), /2025Q1.*G5 100% → G6 98%/);
  assert.match(await page.locator("#pair-digests").innerText(), /67c6ce22a6c82306a1ec3058d1792922cb520b35bbe4fe54c7132800c3df99ff/);
  await page.locator("#stock-exercise summary").click();
  await page.getByRole("button", { name: "Check quarter alone" }).click();
  await status.filter({ hasText: "3/3 ratios agree" }).waitFor();
  assert.match(await page.locator("#pair-stock").innerText(), /has not been checked/);
  await page.getByRole("button", { name: "Check against prior close" }).click();
  await status.filter({ hasText: "Stock differs by 180 kg" }).waitFor();
  assert.match(await status.innerText(), /2025Q4 close I9 · 100 kg.*2026Q1 opening H2 · 280 kg/);
  assert.equal(await page.locator("#pair-download").getAttribute("href"), null);
  await page.getByRole("button", { name: "Try 100 kg opening" }).click();
  await status.filter({ hasText: "1/3 ratios agree" }).waitFor();
  assert.match(await page.locator("#pair-result").innerText(), /\+180 kg/);
  assert.match(await page.locator("#pair-prior").innerText(), /df25ca127ce8884d91bcfcbef21a99c200c86a7e1429227bb836531f0ea92a11/);
  const [bundle] = await Promise.all([page.waitForEvent("download"), page.locator("#pair-zip").click()]);
  assert.equal(bundle.suggestedFilename(), "gold_review.zip");
  const zipHash = createHash("sha256").update(readFileSync(await bundle.path())).digest("hex");
  assert((await page.locator("#pair-zip-hash").innerText()).includes(zipHash));
  await page.getByRole("button", { name: "Return to original example" }).click();
  assert.equal(await page.locator("#pair-zip").getAttribute("href"), null);
  assert.equal(await page.locator("#pair-zip-hash").textContent(), "");
  assert.equal(await page.locator("#pair-download").getAttribute("href"), null);
  assert.equal(await page.locator("#stock-download").getAttribute("href"), null);
  await page.goBack();
  await page.locator(".hero-copy a[href='/review/']").click();
  await page.locator(".review.interactive").waitFor();
  assert.equal(await page.locator(".pairs details").count(), 7);
  assert.equal(await page.getByRole("slider", { name: "Recovery target" }).count(), 1);
  assert.equal(await page.getByRole("slider", { name: "Richer lot left on pile" }).count(), 1);
  assert.deepEqual(await page.evaluate(() =>
    [...document.querySelectorAll<HTMLInputElement>("main input, main select")].filter((el) => !el.labels?.length).map((el) => el.id)
  ), []);
  if (process.env.FM_REVIEW_CORPUS === "1") await originals(page);
  await page.getByLabel("First survey").check();
  assert(await page.locator("#mix").isDisabled());
  assert.match(await page.locator("#decision").innerText(), /FMINE-REF-101/);
  await page.getByLabel("Correction").check();
  await page.locator("#mix").press("Home");
  assert.match(await page.locator("#decision").innerText(), /100 g.*below.*400 g/s);
  await page.locator("#mix").press("End");
  assert.match(await page.locator("#decision").innerText(), /400 g.*above.*100 g/s);
  await page.locator("#target").press("ArrowRight");
  assert.equal(await page.locator('[data-result="Meets"]').count(), 0);
  assert.match(await page.locator("#pocket").innerText(), /Some blends miss the 86%/);
  await page.locator("#outcome").fill("200");
  assert.match(await page.locator("#score").innerText(), /Outside.*263\.752433/);
  await page.locator("#site").selectOption({ label: "Pueblo Viejo" });
  assert.match(await page.locator("#score").innerText(), /Inside.*103\.364997/);
  await page.emulateMedia({ media: "print" });
  assert.match(await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme), /light/);
  assert(await page.locator("#pocket").isVisible());
  assert.match(await page.locator("#pocket").innerText(), /Some blends miss the 86%/);
  assert(await page.locator("#print-score").isVisible());
  assert.match(await page.locator("#print-score").innerText(), /Hypothetical.*Pueblo Viejo.*200 koz.*103\.364997/);
  await page.emulateMedia({ media: "screen" });
  await page.locator("#outcome").fill("-2");
  assert.doesNotMatch(await page.locator("#score").innerText(), /Score/);
  assert.equal(await page.locator("#print-score").textContent(), "");
  // Exercise the browser download even when smoke runs against a deployment
  // without a local build. An ordinary fetch can miss edge-injected scripts.
  {
    const [download] = await Promise.all([
      page.waitForEvent("download", { timeout: 5000 }),
      page.getByRole("link", { name: "Save offline copy" }).click(),
    ]);
    assert.equal(download.suggestedFilename(), "FrankenMining-review.html");
    const bytes = readFileSync(await download.path());
    const file = process.env.OUT_DIR && resolve(process.env.OUT_DIR, "mine-review.html");
    if (file) assert(bytes.equals(readFileSync(file)), "Download differs from the tested build");
    const offline = watch(await browser.newPage({ userAgent }));
    const requests: string[] = [];
    offline.on("request", (req) => { if (req.url().startsWith("http")) requests.push(req.url()); });
    await offline.context().setOffline(true);
    if (file) await offline.goto(Bun.pathToFileURL(file).href);
    else await offline.setContent(bytes.toString("utf8"));
    assert.equal(await offline.locator("script[src]").count(), 0, "Offline copy contains an external script");
    await offline.locator(".review.interactive").waitFor({ timeout: 5000 });
    await offline.getByRole("slider", { name: "Recovery target" }).press("End");
    assert.match(await offline.locator("#pocket").innerText(), /Every blend misses the 95%/);
    await offline.locator("#outcome").fill("0");
    assert.match(await offline.locator("#score").innerText(), /Outside.*2263\.752433/);
    if (file && process.env.FM_REVIEW_CORPUS === "1") await originals(offline);
    assert.deepEqual(requests, []);
    await offline.close();
  }

  // Chromium restores controls after the module runs when returning from search.
  await page.getByLabel("First survey").check();
  await page.locator("#target").press("End");
  await page.goto('/search/?q="disputed close"');
  await page.locator('#results a[href^="/review/"]').first().waitFor({ timeout: 10000 });
  await page.goBack();
  await page.locator(".review.interactive").waitFor();
  await page.waitForFunction(() => {
    const slider = document.querySelector<HTMLInputElement>("#target")!;
    const held = document.querySelector<HTMLInputElement>('input[name="asof"][value="29"]')!.checked;
    return document.querySelector("#threshold")!.textContent === `At ${slider.value}%` &&
      document.querySelector("#decision")!.hasAttribute("data-hold") === held &&
      document.querySelector<HTMLInputElement>("#mix")!.disabled === held;
  }, undefined, { timeout: 3000 });
  assert.equal(await page.locator("#threshold").innerText(), "At 95%");
  assert.match(await page.locator("#decision").innerText(), /FMINE-REF-101/);
  assert.equal(await page.locator(".pairs input").first().evaluate((e: HTMLInputElement) => e.files?.length), 0);

  /* The library and the search page. */
  await page.goto("/plan/");
  assert((await page.locator('a[href^="/plan/"]').count()) >= 58);
  await page.goto("/search/?q=pseudoflow");
  const hit = page.locator("#results a").first();
  await hit.waitFor({ timeout: 20_000 });
  assert((await page.locator("#results mark").count()) > 0);
  await hit.click();
  await page.waitForURL((u) => /^\/plan\/.+/.test(u.pathname));
  const hash = decodeURIComponent(new URL(page.url()).hash.slice(1));
  if (hash) assert(await page.evaluate((id) => !!document.getElementById(id), hash), `No #${hash}`);
  await page.goto('/search/?q="jzqxvfjzqxvf"');
  await page.getByRole("status").filter({ hasText: /no (matching|sections)/i }).waitFor({ timeout: 20_000 });
  const missing = await page.goto("/no-such-page/");
  assert.equal(missing!.status(), 404);

  /* Headings step down one level at a time. */
  for (const path of ["/", "/review/", "/plan/13/", "/plan/20/", "/plan/appendix-k/"]) {
    await page.goto(path);
    const skip = await page.evaluate(() => {
      let last = 0;
      for (const h of document.querySelectorAll("main h1, main h2, main h3, main h4, main h5, main h6")) {
        const n = Number(h.tagName[1]);
        if (last && n > last + 1) return `h${last} to h${n}: ${h.textContent}`;
        last = n;
      }
      return "";
    });
    assert.equal(skip, "", `${path} skips a heading level, ${skip}`);
  }

  /* Share cards. */
  for (const path of ["/", "/review/", "/plan/", "/search/", "/plan/introduction/", "/plan/13/", "/plan/20/", "/plan/appendix-k/"]) {
    await page.goto(path);
    const meta = await page.evaluate(() =>
      Object.fromEntries(
        [...document.querySelectorAll<HTMLMetaElement>('meta[property^="og:"],meta[name^="twitter:"]')].map((m) => [
          m.getAttribute("property") ?? m.name,
          m.content,
        ]),
      ),
    );
    for (const key of ["og:title", "og:description", "og:image:alt", "twitter:title", "twitter:image:alt"])
      assert(meta[key], `${path} has no ${key}`);
    for (const [key, height] of [["og:image", 630], ["twitter:image", 600]] as const) {
      const at = new URL(meta[key]!);
      assert(at.searchParams.get("v"), `${path} ${key} has no content hash`);
      const image = await page.evaluate(async (src) => {
        const r = await fetch(src);
        const blob = await r.blob();
        const bitmap = await createImageBitmap(blob);
        return { type: r.headers.get("content-type"), bytes: blob.size, w: bitmap.width, h: bitmap.height };
      }, at.pathname + at.search);
      assert.equal(image.type, "image/jpeg");
      assert(image.bytes > 20_000, `${path} ${key} is ${image.bytes} bytes`);
      assert.deepEqual([image.w, image.h], [1200, height], `${path} ${key}`);
    }
  }

  /* Phones: no sideways scrolling anywhere, the menu opens, and the reader has its dock. */
  const phone = watch(
    await browser.newPage({ userAgent, baseURL: base, viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true }),
  );
  for (const path of ["/", "/review/", "/plan/", "/plan/13/", "/plan/appendix-k/", "/search/"]) {
    await phone.goto(path);
    await phone.evaluate(() => document.fonts.ready);
    if (path === "/") assert(await phone.locator(".stats b").evaluateAll((els) =>
      els.length === 5 && els.every((e) => e.scrollWidth <= e.clientWidth)));
    if (path === "/review/") await phone.locator(".pairs summary").first().click();
    const end = await phone.evaluate(() => document.documentElement.scrollHeight);
    for (let y = 0; y < Math.min(end, 40_000); y += 2500) {
      await phone.evaluate((to) => scrollTo({ top: to, behavior: "instant" }), y);
      await phone.waitForTimeout(60);
    }
    assert((await overflow(phone)) <= 0, `${path} scrolls sideways by ${await overflow(phone)} px`);
    if (path === "/" || path === "/review/") {
      await phone.setViewportSize({ width: 320, height: 740 });
      assert((await overflow(phone)) <= 0, `${path} scrolls sideways on a narrow phone`);
      await phone.setViewportSize({ width: 390, height: 844 });
    }
    assert.equal(await phone.locator(".dock").isVisible(), path.startsWith("/plan/") && path !== "/plan/");
    await phone.evaluate(() => scrollTo({ top: 0, behavior: "instant" }));
    await phone.locator(".menu summary").click();
    assert(await phone.locator(".menu nav").isVisible());
  }

  /* Without JavaScript the text is all there. */
  const plain = await browser.newContext({ userAgent, javaScriptEnabled: false, baseURL: base });
  const text = await plain.newPage();
  await text.goto("/");
  assert((await text.locator("main").innerText()).length > 8000);
  assert(await text.locator('img[src*="/media/lineup"]').first().isVisible());
  await text.goto("/review/");
  assert.match(await text.locator("#north-mara").innerText(), /1,285.*1,233\.51.*51\.49/s);
  assert.match(await text.locator("#cost-evidence").innerText(), /15 of 16 mine checks fit.*418 oz.*29m.*24m.*5m/s);
  assert.match(await text.locator("#shift").innerText(), /FMINE-REF-101.*US\$1,500/s);
  assert.equal(await text.locator("#forecast tbody tr").count(), 3);
  assert.equal(await text.locator("[data-interactive]:visible").count(), 0);
  await text.goto("/plan/13/");
  assert((await text.locator("main").innerText()).length > 30_000);
  await plain.close();

  assert.deepEqual(errors, []);
  console.log(`Verified ${ids.length} figures, the mine review, palette, search, share cards, headings and phone layout at ${base}`);
  if (process.env.FM_REVIEW_CORPUS === "1")
    console.log(`Verified 7/7 original pairs, altered bytes and duplicate-file refusals${process.env.OUT_DIR ? " online and offline" : ""}.`);
} finally {
  await browser.close();
}
