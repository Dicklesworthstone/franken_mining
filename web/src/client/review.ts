import { decision, holdbacks, pocketResult, score } from "../reconciliation";
import { goldFinding, nextGoldQuarter } from "../gold";
import { compareExports, fingerprint, sampleWindow } from "../gold-exports";

const mix = document.querySelector<HTMLInputElement>("#mix")!;
const panel = document.querySelector<HTMLElement>("#decision")!;
const first = document.querySelector<HTMLInputElement>('input[name="asof"][value="29"]')!;
function replay() {
  const rich = mix.valueAsNumber;
  mix.disabled = first.checked;
  mix.setAttribute("aria-valuetext", first.checked ? "On hold" : `${rich} dry tonnes`);
  panel.toggleAttribute("data-hold", first.checked);
  document.getElementById("mix-label")!.textContent = first.checked ? "On hold" : `${rich} dry t`;
  panel.innerHTML = decision(first.checked ? 29 : 30, rich);
}
mix.addEventListener("input", replay);
document.querySelectorAll('input[name="asof"]').forEach((e) => e.addEventListener("change", replay));

const target = document.querySelector<HTMLInputElement>("#target")!;
function compareLots() {
  document.getElementById("target-label")!.textContent = target.value + "%";
  document.getElementById("threshold")!.textContent = `At ${target.value}%`;
  const results = holdbacks(target.valueAsNumber);
  target.setAttribute("aria-valuetext", target.value + "%");
  document.getElementById("pocket")!.textContent = pocketResult(target.valueAsNumber);
  document.querySelectorAll<HTMLElement>("[data-result]").forEach((cell, i) => {
    cell.textContent = cell.dataset.result = results[i]!.verdict;
  });
}
target.addEventListener("input", compareLots);

const site = document.querySelector<HTMLSelectElement>("#site")!;
const outcome = document.querySelector<HTMLInputElement>("#outcome")!;
function simulate() {
  const { lo, hi } = site.selectedOptions[0]!.dataset;
  const display = document.getElementById("score")!;
  const printed = document.getElementById("print-score")!;
  printed.hidden = true;
  printed.textContent = "";
  if (!outcome.value) {
    display.textContent = "Enter a value to try a score.";
    return;
  }
  try {
    const { covered, value } = score(lo!, hi!, outcome.value);
    display.textContent = `${covered ? "Inside" : "Outside"} the range · Score ${value} koz`;
    printed.textContent = `Hypothetical · ${site.value} at ${outcome.value} koz · ${display.textContent}`;
    printed.hidden = false;
  } catch {
    display.textContent = "Use 1–9 digits and up to six decimal places. Zero is valid.";
  }
}
site.addEventListener("change", simulate);
outcome.addEventListener("input", simulate);

const goldPeriod = document.querySelector<HTMLSelectElement>("#gold-period")!;
const trial = document.getElementById("gold-trial")!;
const next = document.getElementById("gold-next")!;
const output = document.getElementById("gold-scenario")!;
const edited = document.querySelector<HTMLAnchorElement>("#gold-edited")!;
const handoff = document.getElementById("gold-export")!;
const scenarioDigest = document.getElementById("gold-digest")!;
const embedded = (selector: string) =>
  decodeURIComponent(document.querySelector<HTMLAnchorElement>(selector)!.getAttribute("href")!.split(",")[1]!);
const original = embedded("#gold-download");
let currentText = "";

function showGold() {
  for (const result of document.querySelectorAll<HTMLElement>("#gold-results [data-period]")) {
    result.hidden = result.dataset.period !== goldPeriod.value;
  }
  trial.hidden = output.hidden;
  next.hidden = !trial.hidden;
  try {
    if (!trial.hidden) {
      const opening = Number(trial.querySelector("fieldset")!.dataset.opening);
      const { text, result } = nextGoldQuarter(original, opening,
        key => document.querySelector<HTMLInputElement>("#gold-" + key)!.value);
      // Only normalized numeric inputs enter the shared rendering function.
      output.innerHTML = result;
      if (text === currentText) return;
      currentText = text;
      edited.href = "data:text/plain;charset=utf-8," + encodeURIComponent(text);
      handoff.hidden = false;
      scenarioDigest.textContent = "Calculating worksheet hash…";
      fingerprint(new TextEncoder().encode(text).buffer).then(hash => {
        if (text === currentText) scenarioDigest.textContent = "gold_scenario.toml · SHA-256 " + hash;
      }).catch(() => {
        if (text === currentText) scenarioDigest.textContent = "Scenario fingerprint unavailable.";
      });
      return;
    }
    output.replaceChildren();
  } catch (e) {
    output.textContent = e instanceof Error ? e.message : "Check the scenario inputs.";
  }
  currentText = "";
  handoff.hidden = true;
  edited.removeAttribute("href");
  scenarioDigest.textContent = "";
}
goldPeriod.addEventListener("change", showGold);
trial.addEventListener("input", showGold);
next.addEventListener("click", () => {
  goldPeriod.value = output.dataset.period!;
  showGold();
  document.getElementById("gold-f2")!.focus();
});
document.getElementById("gold-reset")!.addEventListener("click", () => {
  for (const input of trial.querySelectorAll("input")) input.value = input.defaultValue;
  showGold();
});

// Only the standalone document can select CSV files. Both views run the same sample.
const csvFiles = document.querySelector<HTMLInputElement>("#pair-files");
const pairedPeriod = document.querySelector<HTMLSelectElement>("#pair-period")!;
let comparison: Awaited<ReturnType<typeof compareExports>> | undefined;
function showPeriod() {
  if (!comparison) return;
  if (pairedPeriod.selectedIndex < 0) pairedPeriod.selectedIndex = 0;
  const entry = comparison.entries[pairedPeriod.selectedIndex]!;
  const action = document.getElementById("pair-action")!;
  action.textContent = entry.result.factors.flatMap((f, i) => f.matches ? [] :
    [`Check ${entry.reportedCells[i]} in the reported file. F${i + 1} reads ${f.reported}% against a calculated ${f.percent}%.`]).join(" ");
  action.hidden = !action.textContent;
  document.getElementById("pair-next")!.hidden =
    !comparison.entries.some(e => e !== entry && e.result.review);
  // Only a validated quarter label and canonical numeric values enter the renderer.
  document.getElementById("pair-result")!.innerHTML = goldFinding(entry.q, entry.line);
  document.getElementById("pair-source")!.textContent = entry.source;
}

function setupComparison() {
  const paired = document.getElementById("paired")!;
  const status = document.getElementById("pair-status")!;
  const clear = document.getElementById("pair-clear")!;
  const hashes = document.getElementById("pair-digests")!;
  const download = document.querySelector<HTMLAnchorElement>("#pair-download")!;
  const start = document.querySelector<HTMLInputElement>("#pair-first");
  const end = document.querySelector<HTMLInputElement>("#pair-last");
  let selectedWindow: { first: string; last: string } | undefined;
  let version = 0;
  function reset(active: boolean) {
    version++;
    selectedWindow = undefined;
    comparison = undefined;
    for (const id of ["gold-original", "original-cli", "original-hash"])
      document.getElementById(id)!.hidden = active;
    clear.hidden = status.hidden = !active;
    paired.hidden = true;
    pairedPeriod.replaceChildren();
    document.getElementById("pair-result")!.replaceChildren();
    document.getElementById("pair-action")!.textContent = "";
    document.getElementById("pair-source")!.textContent = hashes.textContent = status.textContent = "";
    download.removeAttribute("href");
    return version;
  }
  function invalidateWindow() {
    if (!selectedWindow || (selectedWindow.first === start?.value && selectedWindow.last === end?.value)) return;
    reset(true);
    status.textContent = "Expected window changed. Select both CSV files again.";
  }
  start?.addEventListener("input", invalidateWindow);
  end?.addEventListener("input", invalidateWindow);
  window.addEventListener("pageshow", () => requestAnimationFrame(invalidateWindow));
  window.addEventListener("beforeprint", invalidateWindow);
  async function load(files: Blob[], source: "Sample CSVs" | "Sample with G5 at 100%" | "Selected CSVs") {
    const current = reset(true);
    if (source === "Selected CSVs") selectedWindow = { first: start!.value, last: end!.value };
    status.textContent = "Matching quarters…";
    try {
      const data = await compareExports(files, original, selectedWindow ?? sampleWindow);
      invalidateWindow();
      if (current !== version) return;
      const { entries } = data;
      const factors = entries.flatMap(e => e.result.factors);
      const mismatches = factors.filter(f => !f.matches).length;
      const reviews = entries.filter(e => e.result.review).length;
      const offsets = entries.filter(e => e.result.masked).length;
      status.textContent = `${source} · Expected ${entries[0]!.q.period} to ${entries.at(-1)!.q.period} · ` +
        `${entries.length} matched · ${factors.length - mismatches}/${factors.length} ratios agree. ` +
        `${reviews} of ${entries.length} quarters flagged, including ${offsets} with offsetting deviations.`;
      let first = -1;
      for (const [index, { q, result }] of entries.entries()) {
        const cues = result.factors.flatMap((f, i) => f.matches ? [] : [`F${i + 1} mismatch`]);
        if (cues.length && first < 0) first = index;
        if (result.masked) cues.push("Offset");
        pairedPeriod.add(new Option(`${q.period} · ${cues.join(" + ") || (result.review ? "Outside band" : "In band")}`));
      }
      pairedPeriod.selectedIndex = first >= 0 ? first : Math.max(0, entries.findIndex(e => e.result.review));
      hashes.textContent = `SHA-256 · Balance CSV ${data.balanceHash}\nReported CSV ${data.reportedHash}\ngold_matched.toml ${data.hash}`;
      download.href = "data:text/plain;charset=utf-8," + encodeURIComponent(data.text);
      comparison = data;
      showPeriod();
      paired.hidden = false;
    } catch (error) {
      if (current !== version) return;
      reset(true);
      status.textContent = "No comparison. " + (error instanceof TypeError || error instanceof DOMException
        ? "Check that both CSV files are readable UTF-8." : error instanceof Error ? error.message : "Check both files.");
    }
  }
  pairedPeriod.addEventListener("change", showPeriod);
  document.getElementById("pair-next")!.addEventListener("click", () => {
    if (!comparison) return;
    const entries = comparison.entries;
    const next = entries.findIndex((e, i) => i > pairedPeriod.selectedIndex && e.result.review);
    pairedPeriod.selectedIndex = next < 0 ? entries.findIndex(e => e.result.review) : next;
    showPeriod();
  });
  clear.addEventListener("click", () => reset(false));
  const sample = (name: string) => new Blob([embedded(`a[download="${name}.csv"]`)]);
  document.getElementById("pair-sample")!.addEventListener("click", () =>
    load([sample("balance"), sample("reported")], "Sample CSVs"));
  document.getElementById("pair-revised")!.addEventListener("click", () =>
    load([sample("balance"), sample("revised")], "Sample with G5 at 100%"));
  csvFiles?.addEventListener("change", () => {
    const files = [...(csvFiles.files ?? [])];
    csvFiles.value = "";
    void load(files, "Selected CSVs");
  });
}
setupComparison();

// History traversal can restore form values after the module and pageshow run.
function refresh() {
  showPeriod();
  showGold();
  replay();
  compareLots();
  simulate();
}
refresh();
window.addEventListener("pageshow", () => requestAnimationFrame(refresh));
window.addEventListener("beforeprint", refresh);

async function check(files: File[], pair: HTMLElement) {
  if (files.length !== 2) return "Choose the two original files together.";
  if (!crypto.subtle) return "File checks require a secure browser context.";
  const verified: ArrayBuffer[] = [];
  for (const pin of pair.querySelectorAll<HTMLElement>("[data-hash]")) {
    const index = files.findIndex((f) => f.size === Number(pin.dataset.bytes));
    if (index < 0) return "File size differs. Choose the linked originals for this quarter.";
    const bytes = await files.splice(index, 1)[0]!.arrayBuffer();
    if (await fingerprint(bytes) !== pin.dataset.hash)
      return "SHA-256 differs. This revision cannot be compared.";
    verified.push(bytes);
  }
  const { compare } = await import("./partner");
  const diff = compare(verified[0]!, verified[1]!, Number(pair.dataset.row), Number(pair.dataset.table));
  return `Both hashes verified. Barrick minus AngloGold Ashanti = ${diff} koz at 45% each.`;
}
for (const pair of document.querySelectorAll<HTMLElement>("[data-row]")) {
  const input = pair.querySelector("input")!;
  const status = pair.querySelector("output")!;
  let version = 0;
  input.addEventListener("change", async () => {
    const current = ++version;
    status.textContent = "Checking the source files…";
    const message = await check([...(input.files ?? [])], pair).catch(() => "Cannot read both production rows. No comparison made.");
    if (current === version) status.textContent = message;
  });
}
document.querySelectorAll<HTMLElement>("[data-interactive]").forEach((el) => el.hidden = false);
document.querySelector(".review")!.classList.add("interactive");
for (const button of document.querySelectorAll("#print, #gold-print")) {
  button.addEventListener("click", () => window.print());
}
