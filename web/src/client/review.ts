import { decision, holdbacks, pocketResult, score } from "../reconciliation";
import { nextGoldQuarter } from "../gold";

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
const fingerprint = document.getElementById("gold-digest")!;
const original = decodeURIComponent(document.querySelector<HTMLAnchorElement>("#gold-download")!.href.split(",")[1]!);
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
      fingerprint.textContent = crypto.subtle ? "Calculating worksheet hash…" : "Scenario fingerprint unavailable.";
      crypto.subtle?.digest("SHA-256", new TextEncoder().encode(text)).then(bytes => {
        if (text === currentText) fingerprint.textContent = "gold_scenario.toml · SHA-256 " +
          Array.from(new Uint8Array(bytes), n => n.toString(16).padStart(2, "0")).join("");
      }).catch(() => {
        if (text === currentText) fingerprint.textContent = "Scenario fingerprint unavailable.";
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
  fingerprint.textContent = "";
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

// History traversal can restore form values after the module and pageshow run.
function refresh() {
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
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    if (Array.from(digest, (v) => v.toString(16).padStart(2, "0")).join("") !== pin.dataset.hash)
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
