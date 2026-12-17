// DESIGN. One declared stream per comparison. A code identifies the stream,
// never a new factor definition, ownership basis or measurement convention.
import { assessGold, quarterText, type GoldQuarter } from "./gold";
import { micro, quantity } from "./reconciliation";

const identity = ["period", "site", "stream", "site_profile", "ownership_basis"];
const sampleScope = ["Example Ridge", "North pit to mill A", "open_pit_standard", "project_100_pct"] as const;
const kg = ["resource_au_kg", "grade_control_au_kg", "opening_au_kg", "closing_au_kg", "mill_feed_au_kg"] as const;
const ratios = ["F1_metal_au@v1", "F2_metal_au@v1", "F3_metal_au@v1"];
const headers = { balance: [...identity, ...kg], reported: [...identity, ...ratios] };
export const sampleWindow = { first: "2024Q1", last: "2025Q4" } as const;
export type CloseWindow = { first: string; last: string; codes?: { site: string; stream: string } };
const periodPattern = /^[1-9]\d{3}Q[1-4]$/;

// Keep identifiers literal in CSV, TOML and print. Never infer the requested
// scope from either export or a package that is itself being checked.
function scopeFor({ codes }: CloseWindow) {
  if (codes === undefined) return sampleScope;
  for (const key of ["site", "stream"] as const) {
    if (typeof codes[key] !== "string" || !/^[A-Z][A-Z0-9_-]{0,23}$/.test(codes[key]))
      throw Error(`Enter a ${key} code of 1–24 characters starting with A–Z. Use uppercase letters, digits, hyphens or underscores.`);
  }
  return [codes.site, codes.stream, sampleScope[2], sampleScope[3]] as const;
}

function ordinal(period: string) {
  if (!periodPattern.test(period)) throw Error("Enter expected quarters as YYYYQ1 through YYYYQ4.");
  return Number(period.slice(0, 4)) * 4 + Number(period[5]) - 1;
}

// DESIGN. Enumerate the agreed window independently of either export. Otherwise
// dropping the same first or last quarter from both files looks like a clean join.
function periods({ first, last }: CloseWindow) {
  const start = ordinal(first);
  const length = ordinal(last) - start + 1;
  if (length < 1 || length > 40) throw Error("Expect 1–40 consecutive quarters, earliest first.");
  return Array.from({ length }, (_, i) => `${Math.floor((start + i) / 4)}Q${1 + (start + i) % 4}`);
}

const csv = (records: (string | number)[][]) => records.map(r => r.join(",") + "\r\n").join("");

export function blankGoldTemplates(expected: CloseWindow) {
  const scope = scopeFor(expected);
  const rows = periods(expected).map(period => [period, ...scope]);
  const blank = (header: string[]) => csv([header, ...rows.map(r => r.concat(Array<string>(header.length - r.length).fill("")))]);
  return { balance: blank(headers.balance), reported: blank(headers.reported) };
}

export function goldTemplates(rows: GoldQuarter[]) {
  const scope = sampleScope;
  return {
    balance: csv([headers.balance, ...rows.map(q => [q.period, ...scope, ...kg.map(k => q[k])])]),
    // An independently ordered report makes a positional match visibly wrong.
    reported: csv([headers.reported, ...rows.slice().reverse().map(q =>
      [q.period, ...scope, q.pack_f1_ratio, q.pack_f2_ratio, q.pack_f3_ratio])]),
  };
}

export async function fingerprint(bytes: ArrayBuffer) {
  if (!crypto.subtle) throw Error("SHA-256 is unavailable. Open the saved HTML in a local browser.");
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), n => n.toString(16).padStart(2, "0")).join("");
}

// One physical line per record. A valid cell may be quoted but none of these
// columns permits an embedded comma, quote or newline. Never skip a blank row.
function cells(line: string) {
  return line.split(",").map(value => value.replace(/^"([^"]*)"$/, "$1"));
}

async function readTable(file: Blob, scope: ReturnType<typeof scopeFor>) {
  if (!file.size || file.size > 65536) throw Error("Each CSV must contain data and fit within 64 KiB.");
  const bytes = await file.arrayBuffer();
  const lines = new TextDecoder("utf-8", { fatal: true }).decode(bytes).split(/\r?\n/);
  if (lines.at(-1) === "") lines.pop();
  const header = cells(lines.shift()!);
  const role = (["balance", "reported"] as const).find(k =>
    header.length === headers[k].length && headers[k].every((v, i) => v === header[i]));
  if (!role) throw Error("Unknown CSV header. Use the original column names, order, units and factor versions.");
  if (!lines.length || lines.length > 40) throw Error(`Use 1–40 quarters in the ${role} file.`);
  const rows = new Map<string, { line: number; values: string[] }>();
  lines.forEach((line, i) => {
    const fields = cells(line);
    const period = fields[0]!;
    const where = `${role} row ${i + 2}`;
    if (fields.length !== header.length) throw Error(`${where} needs ${header.length} columns.`);
    if (!periodPattern.test(period)) throw Error(`${where} needs a quarter such as 2025Q1.`);
    if (rows.has(period)) throw Error(`${where} repeats ${period}. Use one row per quarter.`);
    scope.forEach((v, j) => {
      if (v !== fields[j + 1]) throw Error(`${where} has a different ${header[j + 1]}. Expected ${v}.`);
    });
    const values = fields.slice(identity.length);
    values.forEach((v, j) => {
      const field = header[identity.length + j];
      if (role === "balance") {
        if (!/^\d{1,9}$/.test(v)) throw Error(`${where}, ${field} needs 1–9 digits in whole kg.`);
      } else {
        try { values[j] = quantity(micro(v)); }
        catch { throw Error(`${where}, ${field} needs a nonnegative ratio with up to six decimals.`); }
      }
    });
    rows.set(period, { line: i + 2, values });
  });
  return { role, rows, hash: await fingerprint(bytes), bytes: new Uint8Array(bytes) };
}

export async function compareExports(files: Blob[], original: string, expected: CloseWindow) {
  const quarters = periods(expected);
  const scope = scopeFor(expected);
  if (files.length !== 2) throw Error("Choose both CSV files together.");
  const tables = await Promise.all(files.map(file => readTable(file, scope)));
  const balance = tables.find(t => t.role === "balance");
  const reported = tables.find(t => t.role === "reported");
  if (!balance || !reported) throw Error("Choose one balance file and one reported file.");
  for (const table of tables) {
    for (const period of table.rows.keys()) {
      if (!quarters.includes(period))
        throw Error(`${period} in ${table.role} is outside the expected window ${quarters[0]} to ${quarters.at(-1)}.`);
    }
  }
  // Preserve the pinned worksheet's definitions, never a template quarter.
  const sample = original.split("\n\n", 1)[0]!;
  const evidence = scope === sampleScope ? "synthetic" : "assumed";
  const header = evidence === "synthetic" ? sample : sample
    .replace("# DESIGN. Invented, single-stream open pit.", "# DESIGN. Assumed inputs, uncalibrated. One declared open-pit stream.")
    .replace(`site = "${sampleScope[0]}"`, `site = "${scope[0]}"`)
    .replaceAll(`_stream = "${sampleScope[1]}"`, `_stream = "${scope[1]}"`);
  const lines = header.split("\n");
  if (evidence === "assumed" && (!lines.includes(`site = "${scope[0]}"`) ||
    !lines.includes(`mine_stream = "${scope[1]}"`) || !lines.includes(`mill_stream = "${scope[1]}"`) ||
    !header.startsWith("# DESIGN. Assumed inputs, uncalibrated.")))
    throw Error("Check the stream declarations in the worksheet template.");
  lines.push(`# Balance CSV SHA-256 ${balance.hash}`, `# Reported CSV SHA-256 ${reported.hash}`);
  let previousClose: number | undefined;
  const entries = quarters.map(period => {
    const b = balance.rows.get(period);
    const r = reported.rows.get(period);
    if (!b && !r) throw Error(`Missing quarter ${period} in both files. Check the exports against the expected window.`);
    if (!b) throw Error(`Missing balance for ${period}.`);
    if (!r) throw Error(`Missing reported ratios for ${period}.`);
    const q: GoldQuarter = {
      period, resource_au_kg: Number(b.values[0]), grade_control_au_kg: Number(b.values[1]),
      opening_au_kg: Number(b.values[2]), closing_au_kg: Number(b.values[3]), mill_feed_au_kg: Number(b.values[4]),
      pack_f1_ratio: r.values[0]!, pack_f2_ratio: r.values[1]!, pack_f3_ratio: r.values[2]!,
    };
    if (previousClose !== undefined && q.opening_au_kg !== previousClose)
      throw Error(`Balance H${b.line} · ${period} opening stock must match the previous close of ${previousClose} kg.`);
    previousClose = q.closing_au_kg;
    let result: ReturnType<typeof assessGold>;
    try { result = assessGold(q); }
    catch (e) { throw Error(`Balance row ${b.line} · ${period}. ${(e as Error).message}`); }
    const reportedCells = ["F", "G", "H"].map(column => column + r.line);
    const source = `Balance F${b.line}:J${b.line} · Reported ` + reportedCells.map((cell, i) => `F${i + 1} ${cell}`).join(", ");
    lines.push("", "# " + source);
    const line = lines.length + 1;
    lines.push(...quarterText(q).trimEnd().split("\n"));
    return { q, line, source, balanceRow: b.line, reportedCells, result };
  });
  const text = lines.join("\n") + "\n";
  return { entries, header, text, scope, evidence, hash: await fingerprint(new TextEncoder().encode(text).buffer),
    balanceHash: balance.hash, reportedHash: reported.hash, balance: balance.bytes, reported: reported.bytes };
}

export type Submission = Awaited<ReturnType<typeof compareExports>>;
const amounts = ["Resource model", "Grade control", "Opening stock", "Closing stock", "Mill feed"];

// DESIGN. Use only a deliberately retained submission. Include exactly the
// preceding observation as context so recon run checks the opening balance.
// Never duplicate overlapping quarters or imply that the earlier row was refiled.
export async function carryGold(prior: Submission, current: Submission) {
  if (prior.header !== current.header) throw Error("The worksheets use different definitions.");
  const first = current.entries[0]!;
  const last = prior.entries.at(-1)!;
  if (current.entries.at(-1)!.q.period < prior.entries[0]!.q.period)
    throw Error("The selected window predates the kept files. Keep the earlier close first.");
  if (ordinal(first.q.period) > ordinal(last.q.period) + 1)
    throw Error(`Missing quarters between the kept close ${last.q.period} and ${first.q.period}. Supply consecutive exports.`);
  const previous = prior.entries.find(e => ordinal(e.q.period) === ordinal(first.q.period) - 1);
  // A revision beginning at or before the first kept row has no earlier anchor.
  if (!previous) return;
  const close = `${previous.q.period} close I${previous.balanceRow} · ${previous.q.closing_au_kg} kg`;
  const open = `${first.q.period} opening H${first.balanceRow} · ${first.q.opening_au_kg} kg`;
  const difference = first.q.opening_au_kg - previous.q.closing_au_kg;
  if (difference !== 0)
    throw Error(`Stock differs by ${Math.abs(difference)} kg. Kept ${close}. Submitted ${open}. Check both balance files.`);

  const section = (label: string, data: Submission, rows: Submission["entries"]) => [
    `# ${label} worksheet SHA-256 ${data.hash}`,
    `# Balance CSV SHA-256 ${data.balanceHash}`, `# Reported CSV SHA-256 ${data.reportedHash}`,
    ...rows.map(e => `# ${e.source}\n${quarterText(e.q)}`),
  ].join("\n");
  const text = [current.header, section("Prior close only", prior, [previous]),
    section("Submitted", current, current.entries)].join("\n\n");
  return { close, open, text, hash: await fingerprint(new TextEncoder().encode(text).buffer) };
}

// DESIGN. Only compare submissions for the same declared stream. A change in period
// coverage never resolves an exception. Compare each input even if ratios cancel.
export function goldRevision(prior: Submission, current: Submission) {
  if (prior.header !== current.header) throw Error("The worksheets use different streams or definitions.");
  const previous = new Map(prior.entries.map(e => [e.q.period, e]));
  const added: string[] = [];
  const changes = new Map<string, string[]>();
  let balanceChanges = 0, reportedChanges = 0;
  let stillFlagged = 0, newlyFlagged = 0, noLongerFlagged = 0;
  for (const entry of current.entries) {
    const period = entry.q.period;
    const old = previous.get(period);
    if (!old) {
      added.push(period);
      continue;
    }
    previous.delete(period);
    if (old.result.review && entry.result.review) stillFlagged++;
    else if (old.result.review) noLongerFlagged++;
    else if (entry.result.review) newlyFlagged++;
    const edits: string[] = [];
    kg.forEach((key, i) => {
      if (old.q[key] === entry.q[key]) return;
      const column = "FGHIJ"[i];
      edits.push(`Balance · ${amounts[i]} ${column}${old.balanceRow} ${old.q[key]} kg → ${column}${entry.balanceRow} ${entry.q[key]} kg`);
      balanceChanges++;
    });
    entry.result.factors.forEach((f, i) => {
      const before = old.result.factors[i]!.reported;
      if (before === f.reported) return;
      edits.push(`Reported F${i + 1} · ${old.reportedCells[i]} ${before}% → ${entry.reportedCells[i]} ${f.reported}%`);
      reportedChanges++;
    });
    if (edits.length) changes.set(period, edits);
  }
  const omitted = [...previous.keys()];
  const shared = current.entries.length - added.length;
  return { changes, added, omitted, shared, balanceChanges, reportedChanges,
    stillFlagged, newlyFlagged, noLongerFlagged };
}
