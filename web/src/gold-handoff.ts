// DESIGN. Rebuild a synthetic review from the original bytes. A matching ZIP
// proves reproducibility against this reader, never approval or authorship.
import { strToU8, unzipSync, zipSync, type Unzipped } from "fflate";
import { carryGold, compareExports, fingerprint, goldRevision, type CloseWindow, type Submission } from "./gold-exports";

export type GoldReference = { kind: "prior" | "reference"; data: Submission };

function reviewSheet(data: Submission, reference?: GoldReference) {
  const prior = new Map(reference?.data.entries.map(e => [e.q.period, e.result.review]));
  const changes = reference && goldRevision(reference.data, data).changes;
  const header = ["evidence", "period", "site", "stream", "site_profile", "ownership_basis",
    "review", "prior_review", "expected_au_kg", "mill_feed_au_kg", "mill_minus_expected_au_kg",
    "offset", "reported_mismatches", "outside_band", "balance_cells", "reported_cells",
    "matched_worksheet_line", "changed_inputs"];
  const rows = data.entries.map(({ q, result, balanceRow, reportedCells, line }) => {
    const mismatches = result.factors.flatMap((f, i) => f.matches ? [] : [`F${i + 1} ${reportedCells[i]}`]);
    const outside = result.factors.flatMap((f, i) => f.outside ? [`F${i + 1}`] : []);
    const edits = changes?.get(q.period);
    return [data.evidence, q.period, ...data.scope, result.review, prior.get(q.period) ?? (reference ? "new" : "no_reference"),
      result.delivery, q.mill_feed_au_kg, result.residual, result.masked, mismatches.join(" | "), outside.join(" | "),
      `F${balanceRow}:J${balanceRow}`, reportedCells.join(" "), line, edits?.join(" | ") ?? ""];
  });
  // All cells are generated from typed results and fixed labels. Keep the exact
  // source CSVs separate, including the original quoting and row order.
  return strToU8("\ufeff" + [header, ...rows].map(row => row.map(cell => {
    const value = String(cell);
    return /[",\r\n]/.test(value) ? `"${value.replaceAll('"', '""')}"` : value;
  }).join(",") + "\r\n").join(""));
}

function sourceFiles(data: Submission, prefix = "") {
  return { [prefix + "balance.csv"]: data.balance, [prefix + "reported.csv"]: data.reported,
    [prefix + "gold_matched.toml"]: strToU8(data.text) };
}

export async function goldHandoff(data: Submission, registry: string, reference?: GoldReference) {
  if (data.evidence === "assumed" && reference?.kind === "reference")
    throw Error("A declared stream needs a kept baseline, not a sample reference.");
  const carry = reference?.kind === "prior" ? await carryGold(reference.data, data) : undefined;
  const files: Unzipped = { ...sourceFiles(data), "review.csv": reviewSheet(data, reference),
    "registries/ffactors.toml": strToU8(registry) };
  if (reference) {
    const rows = reference.data.entries;
    const folder = `${reference.kind}-${rows[0]!.q.period}-${rows.at(-1)!.q.period}/`;
    Object.assign(files, sourceFiles(reference.data, folder));
  }
  if (carry) files["gold_carry.toml"] = strToU8(carry.text);
  // ZIP records wall-clock fields. A fixed local date gives the same bytes in
  // each time zone and carries no assertion about when the records were filed.
  const bytes = zipSync(files, { level: 0, mtime: new Date(2000, 0, 1, 12) });
  return { data, reference, carry, bytes, hash: await fingerprint(bytes.buffer) };
}

const folder = /^(prior|reference)-(\d{4}Q[1-4])-(\d{4}Q[1-4])\/$/;
const source = /^(?:balance\.csv|reported\.csv|gold_matched\.toml)$/;

// DESIGN. Only reopen this reader's bounded, uncompressed packages. Compare all
// bytes after regeneration, including every source role, worksheet and definition.
export async function reopenGold(file: Blob, original: string, registry: string, expected: CloseWindow, pinned?: Submission) {
  if (!file.size || file.size > 512 * 1024) throw Error("Choose a review ZIP up to 512 KiB.");
  const bytes = new Uint8Array(await file.arrayBuffer());
  let files: Unzipped;
  let prefix = "";
  const seen = new Set<string>();
  try {
    files = unzipSync(bytes, { filter({ name, compression, size, originalSize }) {
      if (compression || size !== originalSize || size > 65536 || seen.has(name) || seen.size >= 9)
        throw Error();
      seen.add(name);
      if (["review.csv", "registries/ffactors.toml", "gold_carry.toml"].includes(name)) return true;
      const split = name.lastIndexOf("/") + 1;
      const dir = name.slice(0, split);
      if (!source.test(name.slice(split)) || (dir && (!folder.test(dir) || (prefix && prefix !== dir))))
        throw Error();
      if (dir) prefix = dir;
      return true;
    } });
  } catch {
    throw Error("Use the original review ZIP without repacking it.");
  }
  const pair = (dir: string, window: CloseWindow) => compareExports(["balance.csv", "reported.csv"].map(name => {
    const value = files[dir + name];
    if (!value) throw Error(`Missing ${dir}${name} in the review ZIP.`);
    return new Blob([value]);
  }), original, { ...window, codes: expected.codes });
  const data = await pair("", expected);
  const match = folder.exec(prefix);
  let reference: GoldReference | undefined;
  if (match) {
    const prior = await pair(prefix, { first: match[2]!, last: match[3]! });
    reference = { kind: match[1] === "prior" ? "prior" : "reference", data: prior };
  }
  if (pinned && (reference?.kind !== "prior" || reference.data.hash !== pinned.hash))
    throw Error("This ZIP does not use the baseline kept in this tab. Check the prior files.");
  const replay = await goldHandoff(data, registry, reference);
  if (bytes.length !== replay.bytes.length || !bytes.every((b, i) => b === replay.bytes[i]))
    throw Error("The ZIP does not reproduce from its source CSVs and this review’s definitions. Request the original download.");
  return replay;
}
