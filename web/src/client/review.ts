import { decision, holdbacks, pocketResult, score } from "../reconciliation";
import { goldFinding, nextGoldQuarter } from "../gold";
import { blankGoldTemplates, compareExports, fingerprint, goldRevision, sampleWindow, type CloseWindow, type Submission } from "../gold-exports";
import { goldHandoff, reopenGold } from "../gold-handoff";
import { gradeTest, usd } from "../cost";
import { quote, studyResult, type Study } from "../study";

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

// Only the standalone document can select local files. Both views run the same sample.
const csvFiles = document.querySelector<HTMLInputElement>("#pair-files");
const pairedPeriod = document.querySelector<HTMLSelectElement>("#pair-period")!;
type Handoff = Awaited<ReturnType<typeof goldHandoff>>;
let comparison: Submission | undefined;
let revisions = new Map<string, string[]>();
function showPeriod() {
  if (!comparison) return;
  if (pairedPeriod.selectedIndex < 0) pairedPeriod.selectedIndex = 0;
  const entry = comparison.entries[pairedPeriod.selectedIndex]!;
  // A single correction should remain visible while inspecting a surviving exception.
  const period = revisions.size === 1 ? [...revisions.keys()][0]! : entry.q.period;
  const edits = revisions.get(period);
  document.getElementById("pair-edits")!.textContent = edits ? `${period} · ${edits.join("\n")}` : "";
  document.getElementById("pair-change")!.hidden = !revisions.size ||
    (revisions.size === 1 && revisions.has(entry.q.period));
  const action = document.getElementById("pair-action")!;
  action.textContent = entry.result.factors.flatMap((f, i) => f.matches ? [] :
    [`${entry.q.period} · Check ${entry.reportedCells[i]} in the reported file. F${i + 1} reads ${f.reported}% against a calculated ${f.percent}%.`]).join(" ");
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
  const registry = embedded("#gold-registry");
  const zip = document.querySelector<HTMLAnchorElement>("#pair-zip")!;
  const zipHash = document.getElementById("pair-zip-hash")!;
  const contents = document.getElementById("pair-contents")!;
  const openZip = document.querySelector<HTMLInputElement>("#pair-open");
  const expectedHash = document.querySelector<HTMLInputElement>("#pair-expected");
  const readHash = () => expectedHash?.value.trim().toLowerCase();
  const stockDownload = document.querySelector<HTMLAnchorElement>("#stock-download")!;
  const stockReplay = document.getElementById("stock-replay")!;
  const stock = document.getElementById("pair-stock")!;
  const conflict = document.getElementById("pair-conflict")!;
  const start = document.querySelector<HTMLInputElement>("#pair-first");
  const end = document.querySelector<HTMLInputElement>("#pair-last");
  const pin = document.getElementById("pair-pin");
  const reference = document.getElementById("pair-reference");
  const originalHint = reference?.textContent ?? "";
  const gold = document.getElementById("gold")!;
  const identity = document.getElementById("gold-identity")!;
  const stream = document.getElementById("gold-stream")!;
  const sampleIdentity = identity.textContent;
  const sampleStream = stream.textContent;
  const localPanel = document.querySelector<HTMLDetailsElement>("#pair-local")!;
  const localTitle = localPanel.querySelector("summary")!;
  const sampleTitle = localTitle.textContent;
  const fields = document.getElementById("stream-fields");
  const heading = document.getElementById("stream-heading")!;
  const siteCode = document.querySelector<HTMLInputElement>("#stream-site");
  const streamCode = document.querySelector<HTMLInputElement>("#stream-id");
  const templates = document.getElementById("stream-templates");
  const coded = () => !!fields && !fields.hidden;
  const windowForFiles = (): CloseWindow => ({ first: start!.value, last: end!.value,
    codes: coded() ? { site: siteCode!.value, stream: streamCode!.value } : undefined });
  const revision = document.getElementById("pair-revision")!;
  const summary = document.getElementById("pair-summary")!;
  const priorHash = document.getElementById("pair-prior")!;
  let pinned: Submission | undefined;
  let selectedWindow: (CloseWindow & { zipHash?: string }) | undefined;
  let version = 0;
  function reset(active: boolean, expected?: typeof selectedWindow) {
    version++;
    selectedWindow = expected;
    comparison = undefined;
    revisions.clear();
    revision.hidden = priorHash.hidden = true;
    stockReplay.hidden = stock.hidden = conflict.hidden = true;
    stock.textContent = conflict.textContent = "";
    stockDownload.removeAttribute("href");
    if (zip.hasAttribute("href")) URL.revokeObjectURL(zip.href);
    zip.removeAttribute("href");
    zipHash.textContent = contents.textContent = "";
    status.removeAttribute("data-refused");
    summary.textContent = priorHash.textContent = document.getElementById("pair-edits")!.textContent = "";
    if (pin) pin.hidden = true;
    if (!active) {
      pinned = undefined;
      if (reference) reference.textContent = originalHint;
      if (coded()) {
        fields!.hidden = templates!.hidden = true;
        heading.hidden = true;
        gold.removeAttribute("data-coded");
        siteCode!.value = streamCode!.value = "";
        start!.value = sampleWindow.first;
        end!.value = sampleWindow.last;
        expectedHash!.value = "";
        localTitle.textContent = sampleTitle;
        localPanel.open = false;
        refreshTemplates();
      }
    }
    identity.textContent = coded() ? "Declared stream · Assumed inputs · Uncalibrated" : sampleIdentity;
    stream.textContent = coded() ? "Single stream" : sampleStream;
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
  function refreshTemplates() {
    if (!templates) return;
    templates.hidden = true;
    const hint = document.getElementById("stream-hint")!;
    hint.hidden = true;
    const balance = document.querySelector<HTMLAnchorElement>("#stream-balance")!;
    const reported = document.querySelector<HTMLAnchorElement>("#stream-reported")!;
    balance.removeAttribute("href");
    reported.removeAttribute("href");
    if (!coded()) return;
    try {
      const blank = blankGoldTemplates(windowForFiles());
      balance.href = "data:text/csv;charset=utf-8," + encodeURIComponent(blank.balance);
      reported.href = "data:text/csv;charset=utf-8," + encodeURIComponent(blank.reported);
      templates.hidden = false;
    } catch (error) {
      hint.textContent = error instanceof Error ? error.message : "Check both codes and the expected quarters.";
      hint.hidden = false;
    }
  }
  function invalidateWindow() {
    refreshTemplates();
    if (coded()) {
      const scope = selectedWindow?.codes;
      const changed = (codes: { site: string; stream: string }) =>
        codes.site !== siteCode!.value || codes.stream !== streamCode!.value;
      if ((scope && changed(scope)) || (pinned && changed({ site: pinned.scope[0], stream: pinned.scope[1] }))) {
        pinned = undefined;
        reset(true);
        reference!.textContent = "Codes changed. Any kept baseline has been cleared.";
        status.textContent = "Select both CSV files again or reopen the ZIP for this stream.";
        return;
      }
    }
    if (!selectedWindow) return;
    const hashChanged = selectedWindow.zipHash !== undefined && selectedWindow.zipHash !== readHash();
    if (!hashChanged && selectedWindow.first === start?.value && selectedWindow.last === end?.value) return;
    reset(true);
    status.textContent = hashChanged ? "Expected ZIP hash changed. Reopen the ZIP." :
      "Expected window changed. Select both CSV files again or reopen the ZIP.";
  }
  expectedHash?.addEventListener("input", invalidateWindow);
  siteCode?.addEventListener("input", invalidateWindow);
  streamCode?.addEventListener("input", invalidateWindow);
  start?.addEventListener("input", invalidateWindow);
  end?.addEventListener("input", invalidateWindow);
  window.addEventListener("pageshow", () => requestAnimationFrame(invalidateWindow));
  window.addEventListener("beforeprint", invalidateWindow);
  function showRevision(data: Submission, prior: Submission, name: string, carry: Handoff["carry"]) {
    const diff = goldRevision(prior, data);
    revisions = diff.changes;
    const coverage = (label: string, periods: string[]) => periods.length ? ` ${label} ${periods.join(", ")}.` : "";
    const counts = diff.changes.size
      ? `${diff.balanceChanges}/${diff.shared * 5} balance values and ${diff.reportedChanges}/${diff.shared * 3} reported ratios changed. ` +
        `${diff.noLongerFlagged} no longer flagged, ${diff.stillFlagged} still flagged, ${diff.newlyFlagged} newly flagged.`
      : "No input values changed.";
    const revisionText = diff.shared
      ? `${diff.shared} shared quarter${diff.shared === 1 ? "" : "s"}. ${counts}` +
        coverage("Added", diff.added) + coverage("Outside this window", diff.omitted)
      : carry ? "Opening stock matches the prior close." : "No shared quarters. No revision comparison possible.";
    summary.textContent = `Against ${name} · ${revisionText}`;
    priorHash.textContent = `Baseline worksheet SHA-256 ${prior.hash}`;
    if (carry) {
      summary.textContent += ` Balance files · Kept ${carry.close} → submitted ${carry.open}.`;
      stock.textContent = "Totals here cover the selected window. The stock replay also counts the preceding quarter.";
      stockDownload.href = "data:text/plain;charset=utf-8," + encodeURIComponent(carry.text);
      priorHash.textContent += `\ngold_carry.toml SHA-256 ${carry.hash}`;
      stock.hidden = stockReplay.hidden = false;
    }
    revision.hidden = priorHash.hidden = false;
  }
  const sample = (name: string) => new Blob([embedded(`a[download="${name}.csv"]`)]);
  const captions = { initial: "Sample CSVs", revised: "Sample with G5 at 100%", next: "Next sample close",
    local: "Selected CSVs", alone: "Quarter alone", check: "Stock comparison", aligned: "Opening at 100 kg", zip: "Replayed ZIP" };
  async function load(files: Blob[], view: keyof typeof captions) {
    const local = view === "local" || view === "zip";
    const zipHashExpected = view === "zip" ? readHash() : undefined;
    if (coded() && !local) return;
    const current = reset(true, local ? { ...windowForFiles(), zipHash: zipHashExpected } : undefined);
    status.textContent = view === "zip" ? "Rebuilding from packaged CSVs…" : "Matching quarters…";
    let stockSources = "";
    try {
      const localBaseline = selectedWindow && pinned;
      const stockCase = view === "check" || view === "aligned";
      const expected = stockCase || view === "alone" ? { first: "2026Q1", last: "2026Q1" }
        : view === "next" ? { ...sampleWindow, last: "2026Q1" } : selectedWindow ?? sampleWindow;
      const baselineReport = view === "next" || stockCase ? "revised" : "reported";
      let result: Handoff;
      if (view === "zip") {
        if (files.length !== 1) throw Error("Choose one review ZIP.");
        if (zipHashExpected && !/^[0-9a-f]{64}$/.test(zipHashExpected))
          throw Error("The expected ZIP SHA-256 must contain 64 hexadecimal characters.");
        result = await reopenGold(files[0]!, original, registry, expected, pinned);
        if (zipHashExpected && result.hash !== zipHashExpected)
          throw Error("This file differs from the expected ZIP SHA-256. Check the original download and the separate record.");
      } else {
        const [data, prior] = await Promise.all([
          compareExports(files, original, expected),
          view === "initial" || view === "alone" ? undefined : localBaseline ?? (coded() ? undefined :
            compareExports([sample("balance"), sample(baselineReport)], original, sampleWindow)),
        ]);
        if (current !== version) return;
        const kind = localBaseline || stockCase ? "prior" : "reference";
        if (prior && kind === "prior")
          stockSources = `SHA-256 · Kept balance CSV ${prior.balanceHash}\nSubmitted balance CSV ${data.balanceHash}`;
        result = await goldHandoff(data, registry, prior && { kind, data: prior });
        stockSources = "";
      }
      if (current !== version) return;
      invalidateWindow();
      if (current !== version) return;
      const { data, carry, reference: included } = result;
      if (data.evidence === "assumed") {
        identity.textContent = `${data.scope[0]} · ${data.scope[1]} · Assumed inputs · Uncalibrated`;
        stream.textContent = "Open pit · F1_metal_au@v1, F2_metal_au@v1, F3_metal_au@v1 · No site attestation or close";
      }
      const { entries } = data;
      const name = view === "zip" ? "packaged " + (included?.kind === "prior" ? "baseline" : "reference")
        : localBaseline ? "kept files" : baselineReport === "revised" ? "corrected sample" : "original sample";
      if (included) showRevision(data, included.data, name, carry);
      if (!carry && (view === "alone" || local)) {
        stock.textContent = `Opening stock for ${expected.first} has not been checked against a preceding close.`;
        stock.hidden = false;
      }
      if (pin) pin.hidden = !selectedWindow;
      const factors = entries.flatMap(e => e.result.factors);
      const mismatches = factors.filter(f => !f.matches).length;
      const reviews = entries.filter(e => e.result.review).length;
      const offsets = entries.filter(e => e.result.masked).length;
      const matches = `${factors.length - mismatches}/${factors.length} ratios agree.`;
      document.getElementById("pair-controls")!.hidden = entries.length === 1;
      if (entries.length === 1) {
        const gap = entries[0]!.result.residual;
        const message = gap === 0 ? "Mill feed balances." :
          `Mill feed is ${Math.abs(gap).toLocaleString("en-US")} kg ${gap > 0 ? "above" : "below"} expected delivery.`;
        status.textContent = `${captions[view]} · ${expected.first} · ${matches} ${message}`;
      } else {
        status.textContent = `${captions[view]} · Expected ${expected.first} to ${expected.last} · ` +
          `${entries.length} matched · ${matches} ` +
          `${reviews} of ${entries.length} quarters flagged, including ${offsets} with offsetting deviations.`;
      }
      if (view === "zip") status.textContent += zipHashExpected ? " ZIP matches the supplied SHA-256." : " No separate ZIP hash checked.";
      let first = -1;
      for (const [index, { q, result }] of entries.entries()) {
        const cues = result.factors.flatMap((f, i) => f.matches ? [] : [`F${i + 1} mismatch`]);
        if (cues.length && first < 0) first = index;
        if (result.masked) cues.push("Offset");
        const edited = revisions.has(q.period) ? " · Changed" : "";
        pairedPeriod.add(new Option(`${q.period} · ${cues.join(" + ") || (result.review ? "Outside band" : "In band")}${edited}`));
      }
      pairedPeriod.selectedIndex = first >= 0 ? first : Math.max(0, entries.findIndex(e => e.result.review));
      hashes.textContent = `SHA-256 · Balance CSV ${data.balanceHash}\nReported CSV ${data.reportedHash}\ngold_matched.toml ${data.hash}`;
      download.href = "data:text/plain;charset=utf-8," + encodeURIComponent(data.text);
      zip.href = URL.createObjectURL(new Blob([result.bytes], { type: "application/zip" }));
      zipHash.textContent = `gold_review.zip · SHA-256 ${result.hash}`;
      contents.textContent = "The ZIP contains all submitted quarters in review.csv, the original CSVs, worksheet and factor definitions" +
        (included ? ", plus the earlier CSVs and worksheet" : "") + (carry ? " and the stock replay" : "") + ".";
      comparison = data;
      showPeriod();
      paired.hidden = false;
    } catch (error) {
      if (current !== version) return;
      invalidateWindow();
      if (current !== version) return;
      reset(true, selectedWindow);
      status.setAttribute("data-refused", "");
      conflict.textContent = stockSources;
      conflict.hidden = !stockSources;
      const hint = view === "zip" ? "Check that the ZIP and its CSVs are readable." : "Check that both CSV files are readable UTF-8.";
      status.textContent = "No comparison. " + (error instanceof Error && !(error instanceof TypeError || error instanceof DOMException)
        ? error.message : hint);
    }
  }
  pairedPeriod.addEventListener("change", showPeriod);
  function advance(matches: (entry: Submission["entries"][number]) => boolean) {
    if (!comparison) return;
    const entries = comparison.entries;
    const next = entries.findIndex((e, i) => i > pairedPeriod.selectedIndex && matches(e));
    pairedPeriod.selectedIndex = next < 0 ? entries.findIndex(matches) : next;
    showPeriod();
  }
  document.getElementById("pair-next")!.addEventListener("click", () => advance(e => e.result.review));
  document.getElementById("pair-change")!.addEventListener("click", () => advance(e => revisions.has(e.q.period)));
  pin?.addEventListener("click", () => {
    if (!comparison || !reference || !selectedWindow) return;
    pinned = comparison;
    reference.textContent = `Baseline for local files · ${selectedWindow.first} to ${selectedWindow.last} · worksheet ${pinned.hash.slice(0, 12)}. Return to the original example or reload to forget it.`;
    reset(true);
    status.textContent = "Baseline kept in this tab. Select the next two CSV files to compare.";
    csvFiles?.focus();
  });
  clear.addEventListener("click", () => reset(false));
  function beginStream() {
    if (coded()) {
      localPanel.open = true;
      return;
    }
    pinned = undefined;
    fields!.hidden = heading.hidden = false;
    gold.setAttribute("data-coded", "");
    localTitle.textContent = "Set the stream and quarters, then compare two CSVs or reopen a ZIP";
    localPanel.open = true;
    reset(true);
    reference!.textContent = "The first pair stands alone. Keep it to check the next opening against this close.";
    expectedHash!.value = siteCode!.value = streamCode!.value = start!.value = end!.value = "";
    refreshTemplates();
    siteCode!.focus({ preventScroll: true });
  }
  document.getElementById("stream-start")?.addEventListener("click", beginStream);
  document.getElementById("stream-entry")?.addEventListener("click", beginStream);
  document.getElementById("pair-sample")!.addEventListener("click", () =>
    load([sample("balance"), sample("reported")], "initial"));
  document.getElementById("pair-revised")!.addEventListener("click", () =>
    load([sample("balance"), sample("revised")], "revised"));
  document.getElementById("pair-follow")!.addEventListener("click", () =>
    load([sample("next-balance"), sample("next-reported")], "next"));
  for (const view of ["alone", "check", "aligned"] as const) {
    document.getElementById("stock-" + view)!.addEventListener("click", () =>
      load([sample(view === "aligned" ? "opening-100" : "opening-280"), sample("quarter-reported")], view));
  }
  csvFiles?.addEventListener("change", () => {
    const files = [...(csvFiles.files ?? [])];
    csvFiles.value = "";
    void load(files, "local");
  });
  openZip?.addEventListener("change", () => {
    const files = [...(openZip.files ?? [])];
    openZip.value = "";
    void load(files, "zip");
  });
}
setupComparison();

const grade = document.querySelector<HTMLInputElement>("#cost-grade")!;
function updateGrade() {
  grade.setAttribute("aria-valuetext", (grade.valueAsNumber / 100).toFixed(2) + " grams per tonne");
  document.getElementById("cost-trial")!.textContent = gradeTest(grade.valueAsNumber);
}
grade.addEventListener("input", updateGrade);
for (const [id, value] of [["cost-filed", "180"], ["cost-higher", "198"]] as const) {
  document.getElementById(id)!.addEventListener("click", () => {
    grade.value = value;
    updateGrade();
  });
}

const books = document.querySelector<HTMLInputElement>("#cost-books");
if (books) {
  const status = document.getElementById("cost-status")!;
  let version = 0;
  books.addEventListener("change", async () => {
    const current = ++version;
    const files = [...(books.files ?? [])];
    books.value = "";
    status.textContent = "Checking four original workbooks…";
    try {
      const { checkMara } = await import("./partner");
      const checked = await checkMara(files);
      if (current === version) status.textContent = `4/4 originals verified locally. Recomputed increase ${usd(checked.change)}/oz. Change in gap ${usd(checked.gap)}/oz. ` +
        `${checked.matches}/${checked.checks} sales checks fit including the joint venture. ${checked.lines} signed cost entries verified.`;
    } catch (error) {
      if (current === version) status.textContent = "Local verification failed. " +
        (error instanceof Error && !(error instanceof DOMException) ? error.message : "Check the original files.");
    }
  });
}
const costOnly = document.querySelector<HTMLInputElement>("#cost-only")!;
const goldOnly = document.querySelector<HTMLInputElement>("#gold-only")!;
const costBoth = document.querySelector<HTMLInputElement>("#cost-both")!;
const studyOnly = document.querySelector<HTMLInputElement>("#study-only")!;
const scopes = [costBoth, costOnly, goldOnly, studyOnly];
function selectScope(selected: HTMLInputElement | undefined) {
  for (const scope of scopes) scope.checked = scope === selected;
}
for (const scope of scopes) scope.addEventListener("change", () => selectScope(scope.checked ? scope : undefined));

const ownership = document.getElementById("ownership")!;
const choices = ownership.querySelectorAll<HTMLButtonElement>("[data-choice]");
for (const choice of choices) choice.addEventListener("click", () => {
  for (const button of choices) button.setAttribute("aria-pressed", String(button === choice));
  for (const panel of ownership.querySelectorAll<HTMLElement>("[data-submission]"))
    panel.hidden = panel.dataset.submission !== choice.dataset.choice;
});
document.getElementById("ownership-print")!.addEventListener("click", () => {
  const previous = scopes.find(scope => scope.checked);
  selectScope(undefined);
  ownership.setAttribute("data-print-only", "");
  try {
    window.print();
  } finally {
    ownership.removeAttribute("data-print-only");
    selectScope(previous);
  }
});

function setupStudy() {
  const picker = document.querySelector<HTMLSelectElement>("#study-case")!;
  const fee = document.querySelector<HTMLInputElement>("#study-fee")!;
  const result = document.getElementById("study-result")!;
  const download = document.querySelector<HTMLAnchorElement>("#study-download")!;
  const digest = document.getElementById("study-digest")!;
  const command = document.getElementById("study-command")!;
  const print = document.querySelector<HTMLButtonElement>("#study-print")!;
  const models = [...picker.options].map(o => JSON.parse(decodeURIComponent(o.dataset.model!)) as Study);
  const selected = () => models[picker.selectedIndex]!;
  let previous = "";
  function update() {
    const study = selected();
    const key = study.file + "/" + fee.value;
    if (key === previous) return;
    previous = key;
    download.hidden = print.disabled = true;
    download.removeAttribute("href");
    command.textContent = digest.textContent = "";
    try {
      const q = quote(study, fee.value);
      fee.removeAttribute("aria-invalid");
      result.innerHTML = studyResult(study, q);
      download.download = q.fee === study.fee ? study.file : study.file.replace(".toml", `-${q.fee}.toml`);
      download.href = "data:text/plain;charset=utf-8," + encodeURIComponent(q.text);
      command.textContent = `fmine decide card ${download.download} --brief`;
      download.hidden = false;
      fingerprint(new TextEncoder().encode(q.text).buffer).then(hash => {
        if (previous !== key) return;
        digest.textContent = "Worksheet SHA-256 " + hash;
        print.disabled = false;
      }).catch(() => {
        if (previous === key) digest.textContent = "SHA-256 unavailable. Use a local copy to verify the worksheet.";
      });
    } catch (error) {
      fee.setAttribute("aria-invalid", "true");
      result.textContent = error instanceof Error ? error.message : "Check the study fee.";
    }
  }
  function setFee(value: number) {
    fee.value = String(value);
    update();
  }
  picker.addEventListener("change", () => setFee(selected().fee));
  fee.addEventListener("input", update);
  document.getElementById("study-reset")!.addEventListener("click", () => setFee(selected().fee));
  document.getElementById("study-tie")!.addEventListener("click", () => setFee(selected().tie));
  document.getElementById("study-above")!.addEventListener("click", () => setFee(selected().tie + 1));
  print.addEventListener("click", () => {
    update();
    if (print.disabled) return;
    if (!studyOnly.checked) selectScope(undefined);
    window.print();
  });
  return update;
}
const updateStudy = setupStudy();

// History traversal can restore form values after the module and pageshow run.
function refresh() {
  selectScope(scopes.find(scope => scope.checked));
  updateStudy();
  updateGrade();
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
for (const button of document.querySelectorAll("#print, #gold-print, #cost-print, #evidence-print")) {
  button.addEventListener("click", () => {
    if (button.id === "evidence-print") selectScope(costBoth);
    if (button.id === "cost-print" && (goldOnly.checked || studyOnly.checked)) selectScope(undefined);
    if (button.id === "gold-print" && !goldOnly.checked) selectScope(undefined);
    window.print();
  });
}
