import { afterAll, beforeAll, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";
import { chromium, type Browser, type Page } from "playwright-core";
import { originals } from "../src/originals";
import { costSources } from "../src/review";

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

test("the monthly AISC review withholds the subtotal on either same-rate revision", async () => {
  await offline(async page => {
    await page.setViewportSize({ width: 360, height: 800 });
    await page.locator('.opening a[href="#ownership"]').click();
    const section = page.locator("#ownership");
    const result = section.locator("#ownership-result");
    const choose = async (name: string) => {
      await section.getByRole("button", { name, exact: true }).click();
      expect(await section.locator('[aria-pressed="true"]').allTextContents()).toEqual([name]);
      expect(await section.evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
      const text = await result.innerText();
      expect(text.match(/\$15\.0001\/oz/g)).toHaveLength(2);
      return text;
    };
    expect(await result.innerText()).toMatch(/Hold the subtotal.*50% to 60%/s);
    expect(await choose("Original submission")).toMatch(/\$10\.00007.*\$3,000\.02 over 300 oz sold/s);
    const doubled = await choose("Doubled amounts");
    expect(doubled).toContain("Both cost and ounces doubled");
    expect(doubled).not.toContain("300 oz sold");
    const revised = await choose("Revised interest");
    expect(revised).not.toContain("Two sites");
    const [file] = await Promise.all([page.waitForEvent("download"), section.locator("a[download]").click()]);
    expect(file.suggestedFilename()).toBe("attributed_march.toml");
    const input = readFileSync(resolve(import.meta.dir, "../../tests/costs/attributed_march.toml"));
    expect(await Bun.file(await file.path()).text()).toEqual(input.toString());
    expect(await section.innerText()).toContain(createHash("sha256").update(input).digest("hex"));
    const pdf = await page.pdf({ format: "A4" });
    const paper = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
    expect(paper.exitCode).toBe(0);
    const sheets = paper.stdout.toString().split("\f").filter(p => p.includes("Hold the subtotal"));
    expect(sheets).toHaveLength(1);
    expect(sheets[0]).toMatch(/50% to 60%/);
    expect(sheets[0]).not.toContain("300 oz sold");
  });
});

test("the offline study quote, printed choice and downloaded native input stay together", async () => {
  await offline(async page => {
    const result = page.locator("#study-result");
    const fee = page.locator("#study-fee");
    const link = page.locator("#study-download");
    const digest = page.locator("#study-digest");
    const print = page.locator("#study-print");
    const verify = async (file: string, original: number, price: number) => {
      const text = readFileSync(resolve(import.meta.dir, "../../tests/decisions", file), "utf8")
        .replace(`test_cost = "${original}"`, `test_cost = "${price}"`);
      const hash = createHash("sha256").update(text).digest("hex");
      await digest.filter({ hasText: hash }).waitFor();
      const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
      expect(await Bun.file(await download.path()).text()).toBe(text);
      expect(await page.locator("#study-command").innerText()).toBe(`fmine decide card ${download.suggestedFilename()} --brief`);
      return hash;
    };
    await page.locator('.opening a[href="#study"]').click();
    await verify("lumwana_flotation.toml", 12000000, 12000000);
    expect(await result.innerText()).toContain("$17,200,000 difference");
    await page.locator("#study-tie").click();
    expect(await result.innerText()).toContain("Both choices tie");
    await page.locator("#study-above").click();
    expect(await result.innerText()).toMatch(/Act now.*\$1 difference.*passes the 10% limit/s);
    const hash = await verify("lumwana_flotation.toml", 12000000, 29200001);
    await page.locator("#gold-only").check();
    await page.locator("#study-only").check();
    expect(await page.locator("#gold-only").isChecked()).toBeFalse();
    const paper = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    expect(paper.exitCode).toBe(0);
    const pages = paper.stdout.toString().split("\f").filter(p => p.trim());
    expect(pages).toHaveLength(1);
    expect(pages[0]!.replace(/\s/g, "")).toContain(hash);
    expect(pages[0]).toMatch(/Act now.*\$1 difference.*\$29,200,001/s);
    await page.locator("#study-only").uncheck();
    await fee.fill("142000001");
    expect(await result.innerText()).toContain("fails the 10% limit");
    await fee.fill("no");
    expect(await result.innerText()).toContain("whole USD");
    expect(await link.getAttribute("href")).toBeNull();
    expect(await digest.textContent()).toBe("");
    expect(await print.isDisabled()).toBeTrue();
    await page.locator("#study-case").selectOption({ index: 1 });
    expect(await fee.inputValue()).toBe("4000000");
    await fee.fill("14900001");
    expect(await result.innerText()).toMatch(/Study first.*behind \$9,500,000/s);
    await verify("loulo_expansion.toml", 4000000, 14900001);
    await page.locator("#study-reset").click();
    await verify("loulo_expansion.toml", 4000000, 4000000);
    for (const width of [320, 375, 768, 1200]) {
      await page.setViewportSize({ width, height: 810 });
      expect(await page.locator("#study").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    }
  });
}, 30000);

test("offline Kibali review checks seven original pairs and rejects substitutions", async () => {
  await offline(originals);
}, 30000);

test("North Mara checks four originals offline and keeps hypothetical grade separate on paper", async () => {
  await offline(async page => {
    const sources = costSources();
    const books = await Promise.all(sources.map(async ({ file }) => ({
      name: file, mimeType: "application/octet-stream",
      buffer: Buffer.from(await Bun.file(resolve(import.meta.dir, "../../corpus_of_input_docs/downloaded/mine_stats", file)).arrayBuffer()),
    })));
    const section = page.locator("#north-mara");
    const picker = page.locator("#cost-books"), status = page.locator("#cost-status");
    const check = async (files: typeof books, expected: string) => {
      await picker.setInputFiles(files);
      await status.filter({ hasText: expected }).waitFor();
    };
    const print = async (format: "A4" | "Letter" = "A4", count = 1) => {
      const result = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format }) });
      expect(result.exitCode).toBe(0);
      const text = result.stdout.toString();
      expect(text.split("\f").filter(s => s.trim())).toHaveLength(count);
      return text.replace(/\s/g, "");
    };
    await page.locator('a[href="#north-mara"]').click();
    expect(await status.innerText()).toContain("not been checked");
    const history = await section.locator("table").innerText();
    expect(history).toContain("+$1,028.72");
    expect(history).toContain("−$494.78");
    await page.locator("#cost-filed").click();
    expect(await page.locator("#cost-trial").innerText()).toContain("published grade");
    await page.locator("#cost-grade").press("Home");
    expect(await page.locator("#cost-trial").innerText()).toContain("from metal balance to grade");
    await page.locator("#cost-higher").click();
    expect(await page.locator("#cost-trial").innerText()).toContain("$174.22/oz moves from grade to metal balance");
    expect(await section.locator("table").innerText()).toBe(history);
    await page.locator("#gold-only").check();
    await page.locator("#cost-only").check();
    expect(await page.locator("#gold-only").isChecked()).toBeFalse();
    await check([...books].reverse(), "4/4 originals verified");
    expect(await status.innerText()).toContain("17/18 sales checks fit");
    expect(await status.innerText()).toContain("23 signed cost entries verified");
    const paper = await print();
    expect(await print("Letter")).toBe(paper);
    for (const s of ["4/4originalsverified", "$1,233.51", "$51.49", "35,761–36,082", "36,500–37,500",
      "Illustration", "Holdproduction,salesandcostsfixed", "1.98g/t", "$174.22", "Q22026!M5:M19,M21,A32", ...sources.map(p => p.sha256)])
      expect(paper).toContain(s);
    expect(paper).not.toContain("15of16minechecks");
    const evidence = page.locator("#cost-evidence");
    await section.locator('a[href="#cost-evidence"]').click();
    expect(await evidence.locator("details").count()).toBe(18);
    expect(await evidence.locator(".exception").count()).toBe(1);
    await evidence.locator(".exception summary").click();
    expect(await evidence.locator(".exception").innerText()).toContain("Q2 2026!M5, M9, M18, M19, A32 · QTD!A19");
    await page.locator("#cost-both").check();
    expect(await page.locator("#cost-only").isChecked()).toBeFalse();
    const both = await print("A4", 2);
    expect(await print("Letter", 2)).toBe(both);
    for (const s of ["15of16minechecksfit", "418oz", "35.761–36.082", "NevadaGoldMines", "Totalcashcosts54P1178M10+24",
      "Loulo-Gounkoto·80%Withheld·A43", "Tongon·89.7%", "Nocolumn", "Otherowners·sustaining−2P17−3M16−1†",
      "Sustainingcapital11P1417M13+6", "TotalAISC64P1893M17+29", "Signnotdetermined", ...sources.map(p => p.sha256)])
      expect(both).toContain(s);
    expect(both).not.toContain("Q22026!M5,M9,M18,M19");
    await evidence.locator('a[href="#cost-sources"]').click();
    await page.locator("#cost-only").check();
    expect(await page.locator("#cost-both").isChecked()).toBeFalse();
    for (const file of books) {
      const buffer = Buffer.from(file.buffer);
      buffer[0] = buffer[0]! ^ 1;
      await check(books.map(b => b === file ? { ...file, buffer } : b), "SHA-256 differs");
    }
    const failed = await print();
    expect(failed).not.toContain("4/4originalsverified");
    expect(failed).not.toContain("23signedcostentriesverified");
    await check(books.slice(1), "Choose all four");
    await check([...books.slice(1), books[1]!], "Duplicate workbook");
    await check(books, "4/4 originals verified");
    for (const width of [320, 375, 480, 768, 900]) {
      await page.setViewportSize({ width, height: 780 });
      expect(await section.evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
      expect(await evidence.evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
      if (width <= 480) expect(await evidence.locator(".volume-checks th[scope=row]").first().evaluate(
        el => el.getBoundingClientRect().width > el.closest("tr")!.clientWidth * .9)).toBeTrue();
    }
    await page.locator("#gold-only").check();
    expect(await page.locator("#cost-only").isChecked()).toBeFalse();
    expect(await page.locator("#cost-both").isChecked()).toBeFalse();
  });
}, 30000);

test("offline export handoff follows the disputed cell through a correction and clears stale evidence", async () => {
  await offline(async page => {
    await page.setViewportSize({ width: 320, height: 800 });
    const status = page.locator("#pair-status");
    const current = page.locator("#pair-result");
    const original = page.locator("#gold-original");
    const picker = page.locator("#pair-files");
    const saved = page.locator("#pair-download");
    const digest = (s: Buffer) => createHash("sha256").update(s).digest("hex");
    async function download(name: string) {
      const [file] = await Promise.all([page.waitForEvent("download"), page.locator(`a[download="${name}"]`).click()]);
      expect(file.suggestedFilename()).toBe(name);
      return Buffer.from(await Bun.file(await file.path()).arrayBuffer());
    }
    await page.getByText("Edit and recheck the two CSV files").click();
    const balance = await download("balance.csv");
    const report = await download("reported.csv");
    expect(report.toString().split("\r\n")[4]!.split(",")[6]).toBe("0.98");
    await page.getByRole("button", { name: "Compare sample files" }).click();
    await saved.waitFor();
    expect(await original.isVisible()).toBeFalse();
    expect(await status.innerText()).toContain("23/24");
    expect(await current.innerText()).toContain("2025Q1");
    expect(await current.innerText()).toContain("F2 mismatch");
    expect(await page.locator("#pair-source").innerText()).toContain("F2 G5");
    expect(await page.locator("#pair-action").innerText()).toContain("Check G5 in the reported file. F2 reads 98% against a calculated 100%.");
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    const sample = await download("gold_matched.toml");
    await page.getByRole("button", { name: "Try sample G5 at 100%" }).click();
    await status.filter({ hasText: "24/24" }).waitFor();
    const revised = await download("revised.csv");
    expect(revised.toString()).toBe(report.toString().replace("0.98", "1"));
    const correctedWorksheet = await download("gold_matched.toml");
    expect(correctedWorksheet.toString()).toContain(digest(revised));
    const csv = (buffer: Buffer) => ({ buffer, name: "export.csv", mimeType: "text/csv" });
    await page.getByRole("button", { name: "Check next close" }).click();
    await status.filter({ hasText: "25/27" }).waitFor();
    expect(await page.locator("#pair-prior").innerText()).toContain(digest(correctedWorksheet));
    expect(await page.locator("#pair-summary").innerText()).toContain("1 newly flagged. Added 2026Q1");
    expect(await page.locator("#pair-edits").innerText()).toContain("2025Q1 · Reported F2 · G5 100% → G6 98%");
    expect(await page.locator("#pair-action").innerText()).toContain("Check G6");
    const next = await download("gold_matched.toml");
    for (const name of ["next-balance.csv", "next-reported.csv"])
      expect(next.toString()).toContain(digest(await download(name)));
    await page.getByLabel("Inspect a matched quarter").selectOption({ index: 8 });
    expect(await page.locator("#pair-action").innerText()).toContain("Check G2");
    expect(await current.innerText()).toContain("−180 kg");
    await page.getByLabel("Print only the selected quarter").check();
    const follow = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    expect(follow.exitCode).toBe(0);
    expect(follow.stdout.toString().split("\f").filter(p => p.trim())).toHaveLength(1);
    const printed = follow.stdout.toString().replace(/\s/g, "");
    for (const value of ["2025Q1·ReportedF2·G5100%→G698%", "2026Q1·CheckG2", digest(correctedWorksheet), digest(next)])
      expect(printed).toContain(value);
    await picker.setInputFiles([csv(report), csv(balance)]);
    await page.locator("#pair-status").filter({ hasText: "Selected CSVs" }).waitFor();
    expect(await download("gold_matched.toml")).toEqual(sample);
    const selector = page.getByLabel("Inspect a matched quarter");
    await selector.selectOption({ index: 0 });
    expect(await current.innerText()).toContain("−180 kg");
    await selector.selectOption({ index: 4 });
    await page.getByLabel("Print only the selected quarter").check();
    const pdf = await page.pdf({ format: "A4" });
    const print = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
    expect(print.exitCode).toBe(0);
    const pages = print.stdout.toString().split("\f").filter(p => p.trim());
    expect(pages).toHaveLength(1);
    expect(pages[0]).toContain("F2 G5");
    expect(pages[0]).toContain("F2 mismatch");
    for (const bytes of [balance, report, sample]) expect(pages[0]!.replace(/\s/g, "")).toContain(digest(bytes));
    const corrected = Buffer.from(report.toString().replace("0.98", "1"));
    await picker.setInputFiles([csv(balance), csv(corrected)]);
    await status.filter({ hasText: "24/24" }).waitFor();
    expect(await status.innerText()).toContain("3 of 8 quarters flagged");
    expect(await download("gold_matched.toml")).toEqual(correctedWorksheet);
    expect(await current.innerText()).toContain("−180 kg");
    const summary = page.locator("#pair-summary");
    expect(await summary.innerText()).toContain("0/40 balance values and 1/24 reported ratios changed");
    expect(await summary.innerText()).toContain("1 no longer flagged, 3 still flagged, 0 newly flagged");
    expect(await page.locator("#pair-edits").innerText()).toContain("2025Q1 · Reported F2 · G5 98% → G5 100%");
    expect(await page.locator("#pair-prior").innerText()).toContain(digest(sample));
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    for (const period of ["2025Q2", "2025Q3", "2024Q1"]) {
      await page.getByRole("button", { name: "Next exception" }).click();
      expect(await current.innerText()).toContain(period);
    }
    expect(await page.locator("#pair-digests").innerText()).not.toContain(digest(sample));
    await selector.selectOption({ index: 4 });
    expect(await current.innerText()).toContain("All three reported ratios reproduce");
    expect(await page.locator("#pair-action").textContent()).toBe("");
    const first = page.locator("#pair-first");
    const last = page.locator("#pair-last");
    const short = [balance, corrected].map(file =>
      csv(Buffer.from(file.toString().split("\r\n").filter(row => !row.startsWith("2024Q1,")).join("\r\n"))));
    await picker.setInputFiles(short);
    await status.filter({ hasText: "Missing quarter 2024Q1 in both" }).waitFor();
    expect(await saved.getAttribute("href")).toBeNull();
    expect(await current.textContent()).toBe("");
    expect(await summary.textContent()).toBe("");
    expect(await page.locator("#pair-prior").textContent()).toBe("");
    await first.fill("2024Q2");
    await picker.setInputFiles(short);
    await status.filter({ hasText: "21/21" }).waitFor();
    expect(await status.innerText()).toContain("Expected 2024Q2 to 2025Q4");
    expect(await summary.innerText()).toContain("Outside this window 2024Q1");
    await last.fill("2026Q1");
    expect(await status.innerText()).toContain("Select both CSV files again");
    expect(await saved.getAttribute("href")).toBeNull();
    expect(await page.locator("#pair-digests").textContent()).toBe("");
    await first.fill("2024Q1");
    await picker.setInputFiles([csv(balance), csv(corrected)]);
    await status.filter({ hasText: "Missing quarter 2026Q1 in both" }).waitFor();
    await page.locator("#pair-sample").click();
    await status.filter({ hasText: "23/24" }).waitFor();
    expect(await download("gold_matched.toml")).toEqual(sample);
    await last.fill("2025Q4");
    await picker.setInputFiles([csv(balance), csv(corrected)]);
    await status.filter({ hasText: "24/24" }).waitFor();
    await last.evaluate(el => { (el as HTMLInputElement).value = "2026Q1"; });
    const invalidated = Bun.spawnSync(["pdftotext", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    expect(invalidated.stdout.toString()).toContain("Expected window changed");
    expect(invalidated.stdout.toString()).not.toContain("24/24");
    expect(await saved.getAttribute("href")).toBeNull();
    await last.fill("2025Q4");
    await picker.setInputFiles([csv(balance), csv(balance)]);
    await status.filter({ hasText: "No comparison" }).waitFor();
    expect(await saved.getAttribute("href")).toBeNull();
    expect(await current.textContent()).toBe("");
    expect(await page.locator("#pair-digests").textContent()).toBe("");
    await page.emulateMedia({ media: "print" });
    expect(await original.isVisible()).toBeFalse();
    expect(await status.isVisible()).toBeTrue();
    await page.emulateMedia({ media: "screen" });
    // Start a real file digest, then leave before the asynchronous read can publish.
    await page.evaluate(() => {
      document.getElementById("pair-sample")!.click();
      document.getElementById("pair-clear")!.click();
    });
    await page.getByLabel("Inspect a quarter").selectOption("2025Q4");
    expect(await original.innerText()).toContain("2025Q4");
    expect(await saved.getAttribute("href")).toBeNull();
    expect(await current.textContent()).toBe("");
  });
}, 30000);

test("a kept close exposes a reversed correction and changed amounts after a failed retry", async () => {
  await offline(async page => {
    await page.getByText("Edit and recheck the two CSV files").click();
    const template = (name: string) => page.locator(`a[download="${name}.csv"]`).evaluate(el =>
      decodeURIComponent(el.getAttribute("href")!.split(",")[1]!));
    const balance = await template("balance");
    const revised = await template("revised");
    const reported = await template("reported");
    const select = (...files: string[]) => page.locator("#pair-files").setInputFiles(files.map((file, i) =>
      ({ name: `${i}.csv`, mimeType: "text/csv", buffer: Buffer.from(file) })));
    const status = page.locator("#pair-status");
    const edits = page.locator("#pair-edits");
    const summary = page.locator("#pair-summary");
    await select(balance, revised);
    await status.filter({ hasText: "24/24" }).waitFor();
    const hash = (await page.locator("#pair-digests").textContent())!.split(" ").at(-1)!;
    expect(hash).toHaveLength(64);
    await page.getByRole("button", { name: "Keep these files as baseline" }).click();
    expect(await page.locator("#pair-reference").innerText()).toContain(hash.slice(0, 12));
    expect(await page.locator("#pair-download").getAttribute("href")).toBeNull();
    await select(balance, balance);
    await status.filter({ hasText: "No comparison" }).waitFor();
    expect(await summary.textContent()).toBe("");
    await select(reported, balance.replace("1000,1200,100,220,900", "1000,1200,100,220,901"));
    await summary.filter({ hasText: "Against kept files" }).waitFor();
    expect(await page.locator("#pair-prior").innerText()).toContain(hash);
    expect(await summary.innerText()).toContain("1/40 balance values and 1/24 reported ratios changed");
    expect(await summary.innerText()).toContain("1 newly flagged");
    expect(await edits.innerText()).toContain("2024Q1 · Balance · Mill feed J2 900 kg → J2 901 kg");
    await page.locator("#pair-change").click();
    expect(await edits.innerText()).toContain("2025Q1 · Reported F2 · G5 100% → G5 98%");
    expect(await page.locator("#pair-result").innerText()).toContain("F2 mismatch");
    await page.locator("#pair-change").click();
    expect(await edits.innerText()).toContain("Mill feed J2");
    await page.locator("#pair-clear").click();
    expect(await page.locator("#pair-reference").innerText()).not.toContain(hash.slice(0, 12));
    await select(balance, reported);
    await summary.filter({ hasText: "Against original sample" }).waitFor();
    expect(await summary.innerText()).toContain("No input values changed");
    expect(await edits.textContent()).toBe("");
  });
}, 30000);

test("the kept stock check survives a failed submission and replays just the preceding quarter", async () => {
  await offline(async page => {
    await page.setViewportSize({ width: 320, height: 780 });
    await page.locator("#stock-exercise summary").click();
    await page.getByText("Edit and recheck the two CSV files").click();
    const status = page.locator("#pair-status");
    const prior = page.locator("#pair-prior");
    const rejected = page.locator("#pair-conflict");
    const combined = page.locator("#stock-download");
    const submitted = page.locator("#pair-download");
    const inputs = page.locator("#pair-files");
    const digest = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");
    async function save(name: string) {
      const [file] = await Promise.all([page.waitForEvent("download"), page.locator(`a[download="${name}"]`).click()]);
      expect(file.suggestedFilename()).toBe(name);
      return { name, mimeType: "text/csv", buffer: Buffer.from(await Bun.file(await file.path()).arrayBuffer()) };
    }
    async function print() {
      const result = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
      expect(result.exitCode).toBe(0);
      const pages = result.stdout.toString().split("\f").filter(s => s.trim());
      expect(pages).toHaveLength(1);
      return pages[0]!.replace(/\s/g, "");
    }
    const old = await save("balance.csv"), oldReport = await save("revised.csv");
    const wrong = await save("opening-280.csv"), aligned = await save("opening-100.csv");
    const report = await save("quarter-reported.csv");
    expect(wrong.buffer.toString().replace(",280,280,", ",100,280,")).toBe(aligned.buffer.toString());
    await inputs.setInputFiles([oldReport, old]);
    await status.filter({ hasText: "24/24" }).waitFor();
    const kept = await save("gold_matched.toml");
    await page.locator("#pair-pin").click();
    await page.locator("#pair-first").fill("2026Q1");
    await page.locator("#pair-last").fill("2026Q1");
    await page.locator("#gold-only").check();
    await inputs.setInputFiles([wrong, report]);
    await status.filter({ hasText: "Stock differs by 180 kg" }).waitFor();
    expect(await status.innerText()).toContain("Kept 2025Q4 close I9 · 100 kg. Submitted 2026Q1 opening H2 · 280 kg");
    expect(await combined.getAttribute("href")).toBeNull();
    expect(await submitted.getAttribute("href")).toBeNull();
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    const refusal = await print();
    for (const evidence of ["Nocomparison", "I9·100kg", "H2·280kg", digest(old.buffer), digest(wrong.buffer)])
      expect(refusal).toContain(evidence);
    expect(refusal).not.toContain("24/24");
    await inputs.setInputFiles([report, aligned]);
    await status.filter({ hasText: "1/3 ratios agree" }).waitFor();
    expect(await status.innerText()).toContain("Mill feed is 180 kg above expected delivery");
    expect(await page.locator("#pair-controls").isVisible()).toBeFalse();
    expect(await rejected.textContent()).toBe("");
    expect(await page.locator("#pair-summary").innerText()).toContain("2025Q4 close I9 · 100 kg → submitted 2026Q1 opening H2 · 100 kg");
    expect(await page.locator("#pair-result").innerText()).toContain("+180 kg");
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    const one = await save("gold_matched.toml"), both = await save("gold_carry.toml");
    expect(one.buffer.toString()).not.toContain("2025Q4");
    expect(both.buffer.toString().match(/period = ".*"/g)).toEqual(['period = "2025Q4"', 'period = "2026Q1"']);
    for (const file of [kept, old, oldReport, one, aligned, report])
      expect(both.buffer.toString()).toContain(digest(file.buffer));
    const printed = await print();
    for (const evidence of ["1/3ratiosagree", "+180kg", digest(kept.buffer), digest(one.buffer), digest(both.buffer)])
      expect(printed).toContain(evidence);
    expect(printed).not.toContain(digest(wrong.buffer));
    await inputs.setInputFiles([wrong, report]);
    await status.filter({ hasText: "Stock differs" }).waitFor();
    expect(await combined.getAttribute("href")).toBeNull();
    expect(await submitted.getAttribute("href")).toBeNull();
    expect(await prior.textContent()).toBe("");
    expect(await page.locator("#pair-result").textContent()).toBe("");
    await page.locator("#pair-last").fill("2026Q2");
    expect(await rejected.textContent()).toBe("");
    await page.locator("#pair-clear").click();
    await page.locator("#pair-last").fill("2026Q1");
    await inputs.setInputFiles([wrong, report]);
    await status.filter({ hasText: "3/3 ratios agree" }).waitFor();
    expect(await page.locator("#pair-stock").innerText()).toContain("has not been checked");
    expect(await combined.getAttribute("href")).toBeNull();
  });
}, 30000);

test("independent stream codes bind the selected close in two offline browsers and on paper", async () => {
  const choose = async (page: Page, stream: string) => {
    await page.setViewportSize({ width: 375, height: 800 });
    await page.locator(stream === "PIT-A" ? "#stream-entry" : "#stream-start").click();
    expect(await page.locator("#pair-sample").isVisible()).toBeFalse();
    expect(await page.locator("#pair-first").inputValue()).toBe("");
    expect(await page.locator("#pair-last").inputValue()).toBe("");
    expect(await page.locator("#stream-heading").isVisible()).toBeTrue();
    await page.locator("#stream-site").fill("S-07");
    await page.locator("#stream-id").fill(stream);
    expect(await page.locator("#stream-hint").innerText()).toContain("YYYYQ1");
    expect(await page.locator("#stream-reported").getAttribute("href")).toBeNull();
    await page.locator("#pair-first").fill("2025Q3");
    await page.locator("#pair-last").fill("2025Q3");
    await page.locator("#gold-only").check();
  };
  const download = async (page: Page, id: string) => {
    const [file] = await Promise.all([page.waitForEvent("download"), page.locator(id).click()]);
    return Buffer.from(await Bun.file(await file.path()).arrayBuffer());
  };
  const paper = async (page: Page) => {
    const pdf = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    expect(pdf.exitCode).toBe(0);
    const text = pdf.stdout.toString();
    expect(text.split("\f").filter(p => p.trim())).toHaveLength(1);
    return text.replace(/\s/g, "");
  };
  let archive: Buffer<ArrayBuffer>;
  await offline(async page => {
    await choose(page, "PIT-A");
    const status = page.locator("#pair-status");
    const site = page.locator("#stream-site");
    const picker = page.locator("#pair-files");
    const submit = async (kg: string, ratios: string) => {
      const fill = async (id: string, values: string) => {
        const file = (await download(page, "#stream-" + id)).toString();
        expect(file).toContain("S-07,PIT-A,open_pit_standard,project_100_pct");
        const buffer = Buffer.from(file.replace(/,+\r\n$/, "," + values + "\r\n"));
        return { name: id + ".csv", mimeType: "text/csv", buffer };
      };
      await picker.setInputFiles([await fill("reported", ratios), await fill("balance", kg)]);
    };
    await page.locator("#pair-first").fill("2025Q2");
    await page.locator("#pair-last").fill("2025Q2");
    await submit("1000,1100,120,120,1000", "1.1,0.909091,1");
    await status.filter({ hasText: "3/3 ratios agree" }).waitFor();
    expect(await page.locator("#pair-revision").isVisible()).toBeFalse();
    expect(await page.locator("#pair-result").innerText()).toContain("Offsetting deviations");
    await page.locator("#pair-pin").click();
    await page.locator("#pair-first").fill("2025Q3");
    await page.locator("#pair-last").fill("2025Q3");
    await submit("900,900,121,100,897", "1,1,0.975");
    await status.filter({ hasText: "Stock differs by 1 kg" }).waitFor();
    expect(await page.locator("#pair-zip").getAttribute("href")).toBeNull();
    await submit("900,900,120,100,897", "1,1,0.975");
    await status.filter({ hasText: "2/3 ratios agree" }).waitFor();
    expect(await page.locator("#pair-summary").innerText()).toContain("Opening stock matches");
    expect(await page.locator("#pair-action").innerText()).toContain("Check G2");
    archive = await download(page, "#pair-zip");
    const print = await paper(page);
    for (const s of ["S-07", "PIT-A", "UNCALIBRATED", "G2", createHash("sha256").update(archive).digest("hex")])
      expect(print).toContain(s);
    expect(print).not.toMatch(/ExampleRidge|NorthpittomillA|SYNTHETIC/i);
    for (const width of [320, 768, 1220]) {
      await page.setViewportSize({ width, height: 810 });
      expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    }
    await site.fill("S-08");
    expect(await page.locator("#pair-reference").innerText()).toContain("cleared");
    for (const id of ["#pair-zip", "#pair-download", "#stock-download"])
      expect(await page.locator(id).getAttribute("href")).toBeNull();
    expect(await paper(page)).not.toMatch(/S-07|G2|97\.5%/);
    await site.fill("");
    expect(await page.locator("#stream-balance").getAttribute("href")).toBeNull();
    await page.locator("#pair-clear").click();
    expect(await page.locator("#stream-site").inputValue()).toBe("");
    expect(await page.locator("#pair-first").inputValue()).toBe("2024Q1");
    await page.locator("#pair-sample").click();
    await status.filter({ hasText: "23/24" }).waitFor();
    expect(await page.locator("#gold-identity").innerText()).toMatch(/Example Ridge/i);
  });
  await offline(async page => {
    await choose(page, "PIT-B");
    const file = { name: "review.zip", mimeType: "application/zip", buffer: archive };
    const status = page.locator("#pair-status"), open = page.locator("#pair-open");
    await open.setInputFiles(file);
    await status.filter({ hasText: "different stream" }).waitFor();
    expect(await page.locator("#paired").isVisible()).toBeFalse();
    await page.locator("#stream-id").fill("PIT-A");
    await page.locator("#pair-expected").fill(createHash("sha256").update(archive).digest("hex"));
    await open.setInputFiles(file);
    await status.filter({ hasText: "ZIP matches" }).waitFor();
    expect(await download(page, "#pair-zip")).toEqual(archive);
    expect(await paper(page)).toContain("PIT-A");
    await page.locator("#stream-id").evaluate((el: HTMLInputElement) => { el.value = "PIT-C"; });
    expect(await paper(page)).not.toContain("PIT-A");
    expect(await page.locator("#pair-zip").getAttribute("href")).toBeNull();
  });
}, 30000);

test("a second offline browser can reproduce the stock review and detect a changed exception sheet", async () => {
  async function download(page: Page) {
    const [file] = await Promise.all([page.waitForEvent("download"), page.locator("#pair-zip").click()]);
    expect(file.suggestedFilename()).toBe("gold_review.zip");
    return Buffer.from(await Bun.file(await file.path()).arrayBuffer());
  }
  async function print(page: Page) {
    const pdf = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: await page.pdf({ format: "A4" }) });
    expect(pdf.exitCode).toBe(0);
    const text = pdf.stdout.toString();
    expect(text.split("\f").filter(p => p.trim())).toHaveLength(1);
    return text.replace(/\s/g, "");
  }
  let buffer: Buffer<ArrayBuffer>;
  await offline(async page => {
    await page.locator("#stock-exercise summary").click();
    await page.locator("#stock-aligned").click();
    await page.locator("#pair-status").filter({ hasText: "1/3 ratios agree" }).waitFor();
    buffer = await download(page);
    await page.locator("#gold-only").check();
    const paper = await print(page);
    expect(paper).toContain(createHash("sha256").update(buffer).digest("hex"));
    expect(paper).not.toContain("DownloadreviewZIP");
    await page.locator("#stock-check").click();
    await page.locator("#pair-status").filter({ hasText: "Stock differs" }).waitFor();
    expect(await page.locator("#pair-zip").getAttribute("href")).toBeNull();
    expect(await page.locator("#pair-zip-hash").textContent()).toBe("");
  });
  await offline(async page => {
    const input = page.locator("#pair-open"), status = page.locator("#pair-status");
    const file = { name: "gold_review.zip", mimeType: "application/zip", buffer };
    const hash = createHash("sha256").update(buffer).digest("hex");
    await page.getByText("Edit and recheck the two CSV files").click();
    await input.setInputFiles(file);
    await status.filter({ hasText: "outside the expected window" }).waitFor();
    expect(await page.locator("#paired").isVisible()).toBeFalse();
    await page.locator("#pair-first").fill("2026Q1");
    await page.locator("#pair-last").fill("2026Q1");
    await input.setInputFiles(file);
    await status.filter({ hasText: "Replayed ZIP" }).waitFor();
    expect(await status.innerText()).toContain("No separate ZIP hash checked");
    const expected = page.locator("#pair-expected");
    await expected.fill(hash.slice(0, 12));
    expect(await page.locator("#pair-zip").getAttribute("href")).toBeNull();
    await input.setInputFiles(file);
    await status.filter({ hasText: "64 hexadecimal characters" }).waitFor();
    await expected.fill(hash.slice(0, 63) + (hash.endsWith("0") ? "1" : "0"));
    await input.setInputFiles(file);
    await status.filter({ hasText: "differs from the expected ZIP" }).waitFor();
    expect(await page.locator("#paired").isVisible()).toBeFalse();
    await expected.fill(" " + hash.toUpperCase() + " ");
    await input.setInputFiles(file);
    await status.filter({ hasText: "matches the supplied SHA-256" }).waitFor();
    expect(await status.innerText()).toContain("1/3 ratios agree");
    expect(await page.locator("#pair-summary").innerText()).toMatch(/packaged baseline.*close I9 · 100 kg.*opening H2 · 100 kg/);
    expect(await page.locator("#pair-result").innerText()).toContain("+180 kg");
    expect(await page.locator("#pair-zip-hash").innerText()).toContain(hash);
    expect(await download(page)).toEqual(buffer);
    await page.locator("#gold-only").check();
    const paper = await print(page);
    const files = unzipSync(buffer);
    for (const name of ["gold_matched.toml", "gold_carry.toml"])
      expect(paper).toContain(createHash("sha256").update(files[name]!).digest("hex"));
    expect(paper).toContain(hash);
    expect(paper).toContain("ZIPmatchesthesuppliedSHA-256");
    const sheet = strFromU8(files["review.csv"]!);
    expect(sheet).toContain(",820,1000,180,");
    files["review.csv"] = strToU8(sheet.replace(",1000,180,", ",1000,0,"));
    const changed = zipSync(files, { level: 0, mtime: new Date(2000, 0, 1, 12) });
    await input.setInputFiles({ ...file, buffer: Buffer.from(changed) });
    await status.filter({ hasText: "does not reproduce" }).waitFor();
    for (const id of ["pair-zip", "pair-download", "stock-download"])
      expect(await page.locator("#" + id).getAttribute("href")).toBeNull();
    expect(await page.locator("#pair-result").textContent()).toBe("");
    expect(await print(page)).not.toContain(hash);
  });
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
    await page.locator("#original-cli summary").click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.locator("#gold-download").click()]);
    const actual = await Bun.file(await download.path()).text();
    expect(actual).toBe(await Bun.file(resolve(import.meta.dir, "../../tests/recon/gold_pack.toml")).text());
    await page.emulateMedia({ media: "print" });
    expect(await current.innerText()).toContain("2025Q1");
    expect(await current.innerText()).not.toContain("2024Q1");
    expect(await period.isVisible()).toBeFalse();
  });
}, 15000);

test("a synthetic ninth quarter exports exactly the selected evidence and clears stale results", async () => {
  await offline(async page => {
    await page.setViewportSize({ width: 320, height: 800 });
    await page.getByRole("button", { name: "Try the next quarter" }).click();
    const f2 = page.getByLabel("Reported F2");
    const result = page.locator("#gold-scenario");
    const digest = page.locator("#gold-digest");
    const link = page.locator("#gold-edited");
    expect(await result.innerText()).toContain("All three reported ratios reproduce");
    await f2.fill("1");
    expect(await result.innerText()).toContain("Offsetting deviations");
    expect(await result.innerText()).toContain("F2 mismatch");
    expect(await result.innerText()).toContain("−180 kg");
    expect(await result.innerText()).toContain("400 kg");
    expect(await page.locator("#gold").evaluate(el => el.scrollWidth <= el.clientWidth)).toBeTrue();
    const [download] = await Promise.all([page.waitForEvent("download"), link.click()]);
    const bytes = await Bun.file(await download.path()).text();
    const hash = new Bun.CryptoHasher("sha256").update(bytes).digest("hex");
    expect(await digest.innerText()).toContain(hash);
    const { quarter } = Bun.TOML.parse(bytes) as { quarter: Record<string, unknown>[] };
    expect(quarter).toHaveLength(9);
    expect(quarter[8]).toMatchObject({ period: "2026Q1", opening_au_kg: 100, pack_f2_ratio: "1" });
    expect(await result.innerText()).toContain(`WORKSHEET LINE ${bytes.split("\n").lastIndexOf("[[quarter]]") + 1}`);
    const only = page.getByLabel("Print only the selected quarter");
    await only.check();
    await page.emulateMedia({ media: "print" });
    expect(await page.locator("#forecast").isVisible()).toBeFalse();
    const pdf = await page.pdf({ format: "A4" });
    const printed = Bun.spawnSync(["pdftotext", "-layout", "-", "-"], { stdin: pdf });
    expect(printed.exitCode).toBe(0);
    const pages = printed.stdout.toString().split("\f").filter(s => s.trim());
    expect(pages).toHaveLength(1);
    expect(pages[0]).toContain("F2 mismatch");
    expect(pages[0]).toContain("400 kg");
    expect(pages[0]!.replace(/\s/g, "")).toContain(hash);
    expect(await digest.innerText()).toContain(hash);
    expect(await result.innerText()).toContain("F2 mismatch");
    await page.emulateMedia({ media: "screen" });
    await only.uncheck();
    await page.getByLabel("Mill feed (kg)").fill("1080");
    expect(await result.innerText()).toContain("Mill feed balances");
    expect(await result.innerText()).toContain("F3 mismatch");
    expect(await result.innerText()).not.toContain("400 kg");
    expect(await digest.textContent()).not.toContain(hash);
    await page.getByLabel("Mill feed (kg)").fill("1301");
    expect(await result.innerText()).toContain("1 kg unexplained");
    await page.getByLabel("Closing stock (kg)").fill("1300");
    expect(await result.innerText()).toContain("positive");
    expect(await link.getAttribute("href")).toBeNull();
    await page.emulateMedia({ media: "print" });
    expect(await page.locator("#forecast").isVisible()).toBeTrue();
    expect(await digest.textContent()).toBe("");
    expect(await result.innerText()).not.toContain("180 kg");
    await page.emulateMedia({ media: "screen" });
    await page.getByRole("button", { name: "Reset inputs" }).click();
    expect(await result.innerText()).toContain("All three reported ratios reproduce");
    await f2.fill("");
    expect(await link.isVisible()).toBeFalse();
    await page.getByLabel("Inspect a quarter").selectOption("2025Q4");
    expect(await result.textContent()).toBe("");
    expect(await page.locator("#gold-results [data-period]:visible").innerText()).toContain("2025Q4");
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
