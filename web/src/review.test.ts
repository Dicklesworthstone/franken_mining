import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { resolve } from "node:path";
import { strFromU8, strToU8, unzipSync, zipSync } from "fflate";
import { costSources, frozen, goldExample, pairs, review, studies } from "./review";
import { quote, studyResult } from "./study";
import { costBridge, costColumn, mara, reconcileCosts, salesRange, salesRows, salesTest } from "./cost";
import { assessGold, goldFinding, nextGoldQuarter, type GoldQuarter } from "./gold";
import { blankGoldTemplates, carryGold, compareExports, goldRevision, goldTemplates, sampleWindow } from "./gold-exports";
import { goldHandoff, reopenGold } from "./gold-handoff";
import { decision, holdbacks, micro, pocketResult, quantity, score, shift } from "./reconciliation";

const root = resolve(import.meta.dir, "../..");

test("study fees tie on nominal value independently of adverse weights or the downside cap", () => {
  const [lumwana, loulo] = studies();
  // Low and high recovery. At a false high the base circuit loses 300m before costs.
  // Only that branch breaches until net 100m less delay and fee falls below −50m.
  expect(lumwana!.gross).toBe((40 * 40_000_000 + 60 * 582_000_000) / 100);
  expect(lumwana!.actions.map(a => a.mean)).toEqual([328_000_000, 240_000_000, 0]);
  expect(quote(lumwana!, "12000000")).toMatchObject({ delta: 17_200_000, net: 345_200_000, breach: 6 });
  expect(quote(lumwana!, "142000000").breach).toBe(6);
  expect(quote(lumwana!, "142000001").breach).toBe(40);
  // Loulo gross payoffs of 144 and −24 million. The adverse mix is 30/70.
  expect(loulo!.actions.map(a => a.mean)).toEqual([32_500_000, 30_000_000, 0]);
  expect(quote(loulo!, "4000000")).toMatchObject({ delta: 21_500_000, net: 54_000_000, stressed: 20_400_000 });
  const adverseTie = quote(loulo!, "14900000");
  expect(adverseTie).toMatchObject({ delta: 10_600_000, stressed: 9_500_000 });
  expect(studyResult(loulo!, adverseTie)).toContain("tied with $9,500,000");
  for (const [s, tie] of [[lumwana!, 29_200_000], [loulo!, 25_500_000]] as const) {
    expect(s.tie).toBe(tie);
    expect(quote(s, String(s.fee)).text).toBe(readFileSync(resolve(root, "tests/decisions", s.file), "utf8"));
    for (const change of [-1, 0, 1]) {
      const q = quote(s, String(tie + change));
      expect(q.delta).toBe(-change || 0);
      expect(q.text).toBe(s.text.replace(`test_cost = "${s.fee}"`, `test_cost = "${tie + change}"`));
    }
    for (const bad of ["", "-2", "1.0", "12e6", "12,000", "1000000000"]) expect(() => quote(s, bad)).toThrow();
    expect(quote(s, "0").net).toBe(s.gross - s.delay);
  }
  expect(() => studies(file => Buffer.concat([readFileSync(resolve(root, "tests/decisions", file)), Buffer.from("\n")]))).toThrow("Recheck");
});

test("two independently ordered exports preserve the discrepancy, source cells and worksheet bytes", async () => {
  const { rows, text } = goldExample();
  const { balance, reported } = goldTemplates(rows);
  const run = (a: string, b: string, last: string = sampleWindow.last) =>
    compareExports([new Blob([a]), new Blob([b])], text, { first: sampleWindow.first, last });
  const joined = await run(reported, balance);
  expect(await run(balance, reported)).toEqual(joined);
  const hash = (s: string) => createHash("sha256").update(s).digest("hex");
  expect(joined.balanceHash).toBe(hash(balance));
  expect(joined.reportedHash).toBe(hash(reported));
  expect(joined.hash).toBe(hash(joined.text));
  for (const digest of [hash(balance), hash(reported)]) expect(joined.text).toContain(digest);
  const doc = Bun.TOML.parse(joined.text) as { quarter: GoldQuarter[] };
  const { quarter, ...profile } = doc;
  const { quarter: original, ...expected } = Bun.TOML.parse(text) as typeof doc;
  expect(original).toEqual(rows);
  expect(profile).toEqual(expected);
  expect(quarter.map(assessGold)).toEqual(rows.map(assessGold));
  expect(quarter).toEqual(joined.entries.map(e => e.q));
  expect(quarter.map(q => q.period)).toEqual(rows.map(q => q.period));
  for (const [i, entry] of joined.entries.entries()) {
    expect(joined.text.split("\n")[entry.line - 1]).toBe("[[quarter]]");
    expect(entry.source).toBe(`Balance F${i + 2}:J${i + 2} · Reported F1 F${9 - i}, F2 G${9 - i}, F3 H${9 - i}`);
    expect(joined.text.split("\n")[entry.line - 2]).toBe("# " + entry.source);
  }
  const swap = (csv: string) => {
    const lines = csv.split("\r\n");
    [lines[4], lines[5]] = [lines[5]!, lines[4]!];
    return lines.join("\r\n");
  };
  const permuted = await run(balance, swap(reported));
  expect(permuted.reportedHash).not.toBe(joined.reportedHash);
  expect(permuted.hash).not.toBe(joined.hash);
  for (const result of [joined, permuted]) {
    expect(result.entries.filter(e => !e.result.factors[1]!.matches).map(e => e.q.period)).toEqual(["2025Q1"]);
    expect(result.entries[3]!.result.review).toBeFalse();
  }
  expect(permuted.entries[4]!.source).toContain("F2 G6");
  const quoted = "\ufeff" + balance.replace("2024Q1", '"2024Q1"').replaceAll("\r\n", "\n");
  const revised = await run(quoted, reported.replace("1.20,0.8333,1", "1.20,1,1"));
  expect(revised.balanceHash).toBe(hash(quoted));
  expect(revised.entries[0]!.result.masked).toBeTrue();
  expect(revised.entries[0]!.result.factors[1]!.matches).toBeFalse();
  expect(revised.entries[0]!.result.residual).toBe(-180);
  const extension = [...rows, { ...rows[0]!, period: "2026Q1", pack_f2_ratio: "1" }];
  const next = goldTemplates(extension);
  await expect(run(next.balance, next.reported)).rejects.toThrow("2026Q1 in balance is outside");
  const extra = await run(next.balance, next.reported, "2026Q1");
  expect(extra.entries).toHaveLength(9);
  expect(extra.entries[8]!.result).toEqual(revised.entries[0]!.result);
});

test("a declared gold stream binds both source files, the worksheet and every prior in a review ZIP", async () => {
  const { text, registry, rows } = goldExample();
  const codes = { site: "S-07", stream: "PIT-A" };
  const expected = { first: "2025Q1", last: "2025Q2", codes };
  const blank = blankGoldTemplates(expected);
  const base = "S-07,PIT-A,open_pit_standard,project_100_pct";
  expect(blank.balance.split("\r\n").slice(1)).toEqual([`2025Q1,${base},,,,,`, `2025Q2,${base},,,,,`, ""]);
  expect(blank.reported.split("\r\n").slice(1)).toEqual([`2025Q1,${base},,,`, `2025Q2,${base},,,`, ""]);
  const files = (...data: string[]) => data.map(s => new Blob([s]));
  const balance = blank.balance.split("\r\n")[0] + `\n2025Q1,${base},1000,1000,120,120,1000\n2025Q2,${base},1000,1100,120,120,1000\n`;
  const reported = blank.reported.split("\r\n")[0] + `\n2025Q2,${base},1.1,0.909091,1\n2025Q1,${base},1,1,1\n`;
  const prior = await compareExports(files(reported, balance), text, expected);
  const doc = Bun.TOML.parse(prior.text);
  expect(doc).toMatchObject({ site: codes.site, mine_stream: codes.stream, mill_stream: codes.stream,
    ownership_basis: "project_100_pct", site_profile: "open_pit_standard", pack_tolerance_bps: 1 });
  expect(prior.text).not.toContain("Example Ridge");
  expect(prior.entries.map(e => e.result.masked)).toEqual([false, true]);
  const single = { first: "2025Q3", last: "2025Q3", codes };
  const next = blankGoldTemplates(single);
  const current = await compareExports(files(next.balance.replace(",,,,,", ",900,900,120,100,897"),
    next.reported.replace(",,,", ",1,1,0.975")), text, single);
  expect(current.entries[0]!.result.residual).toBe(-23);
  const pkg = await goldHandoff(current, registry, { kind: "prior", data: prior });
  const archive = new Blob([pkg.bytes]);
  const replay = await reopenGold(archive, text, registry, single, prior);
  expect(replay.bytes).toEqual(pkg.bytes);
  expect(replay.carry!.text).toContain('mine_stream = "PIT-A"');
  expect(replay.carry!.text).not.toContain("Example Ridge");
  expect(strFromU8(unzipSync(pkg.bytes)["review.csv"]!)).toContain(`assumed,2025Q3,${base},true,new`);
  const wrong = { ...codes, stream: "PIT-B" };
  await expect(reopenGold(archive, text, registry, { ...single, codes: wrong })).rejects.toThrow("stream");
  await expect(reopenGold(archive, text, registry, { first: single.first, last: single.last })).rejects.toThrow("site");
  const other = await compareExports(files(balance.replaceAll("PIT-A", "PIT-B"), reported.replaceAll("PIT-A", "PIT-B")),
    text, { ...expected, codes: wrong });
  expect(() => goldRevision(other, prior)).toThrow("different streams");
  await expect(carryGold(other, current)).rejects.toThrow("different definitions");
  await expect(goldHandoff(current, registry, { kind: "prior", data: other })).rejects.toThrow("different definitions");
  await expect(goldHandoff(current, registry, { kind: "reference", data: prior })).rejects.toThrow("kept baseline");
  const sample = await compareExports(files(...Object.values(goldTemplates(rows))), text, sampleWindow);
  expect(() => goldRevision(sample, prior)).toThrow("different streams");
  for (const [a, b, reason] of [
    [balance.replaceAll("S-07", "S-08"), reported.replaceAll("S-07", "S-08"), "site"],
    [balance, reported.replace("PIT-A", "PIT-B"), "stream"],
    [balance.replace("open_pit_standard", "underground"), reported, "site_profile"],
    [balance, reported.replace("project_100_pct", "attributable"), "ownership_basis"],
    [balance.replace("1100,120", "1100,119"), reported, "previous close"],
    [blank.balance, reported, "resource_au_kg"],
  ] as const) await expect(compareExports(files(a, b), text, expected)).rejects.toThrow(reason);
  for (const site of ["", "=10", "A,B", 'S"7', "S\n7", " S", "S".repeat(25)]) {
    const invalid = { ...expected, codes: { ...codes, site } };
    expect(() => blankGoldTemplates(invalid)).toThrow("site code");
    await expect(compareExports(files(balance, reported), text, invalid)).rejects.toThrow("site code");
  }
});

test("the handoff keeps the original bytes and every quarter, including clean and reopened figures", async () => {
  const { rows, text, registry } = goldExample();
  const { balance, reported } = goldTemplates(rows);
  const exact = "\ufeff" + balance.replaceAll("Example Ridge", '"Example Ridge"').replaceAll("\r\n", "\n");
  const admit = (a: string, b: string) => compareExports([new Blob([a]), new Blob([b])], text, sampleWindow);
  const original = await admit(exact, reported);
  const first = await goldHandoff(original, registry);
  const swapped = await goldHandoff(await admit(reported, exact), registry);
  expect(first.bytes).toEqual(swapped.bytes);
  expect(first.hash).toBe(createHash("sha256").update(first.bytes).digest("hex"));
  const parts = unzipSync(first.bytes);
  expect(Object.keys(parts)).toEqual(["balance.csv", "reported.csv", "gold_matched.toml", "review.csv", "registries/ffactors.toml"]);
  expect(parts["balance.csv"]).toEqual(strToU8(exact));
  expect(parts["reported.csv"]).toEqual(strToU8(reported));
  expect(strFromU8(parts["gold_matched.toml"]!)).toBe(original.text);
  expect(Buffer.from(parts["registries/ffactors.toml"]!)).toEqual(readFileSync(resolve(root, "registries/ffactors.toml")));
  const sheet = strFromU8(parts["review.csv"]!).trim().split("\r\n");
  expect(sheet).toHaveLength(9);
  expect(sheet[1]).toContain("true,no_reference,1080,900,-180,true,,F1 | F2,F2:J2,F9 G9 H9,17,");
  expect(sheet[2]).toContain("false,no_reference,1120,1120,0,false,,,F3:J3,F8 G8 H8,29,");
  expect(sheet[5]).toContain("true,no_reference,1000,1000,0,false,F2 G5,,F6:J6,F5 G5 H5,65,");
  const reopen = (bytes: Uint8Array<ArrayBuffer>) => reopenGold(new Blob([bytes]), text, registry, sampleWindow);
  expect((await reopen(first.bytes)).data).toEqual(original);
  const fixed = await admit(exact, reported.replace("0.98", "1"));
  const reversed = await goldHandoff(original, registry, { kind: "reference", data: fixed });
  expect(reversed.hash).not.toBe(first.hash);
  const replay = await reopen(reversed.bytes);
  expect(replay.reference?.data.hash).toBe(fixed.hash);
  expect(replay.carry).toBeUndefined();
  const record = strFromU8(unzipSync(replay.bytes)["review.csv"]!).split("\r\n")[5]!;
  expect(record).toContain("true,false,1000,1000,0,false,F2 G5");
  expect(record).toContain("Reported F2 · G5 100% → G5 98%");
});

test("replay rebuilds the stock check and refuses any disagreement with the source pair or expected close", async () => {
  const { rows, text, registry } = goldExample();
  const single = { first: "2026Q1", last: "2026Q1" };
  const admit = (values: GoldQuarter[], window: typeof single) =>
    compareExports(Object.values(goldTemplates(values)).map(v => new Blob([v])), text, window);
  const previous = await admit(rows, sampleWindow);
  const reference = { kind: "prior", data: previous } as const;
  const q = { ...rows[4]!, period: single.first, pack_f2_ratio: "1", closing_au_kg: 280 };
  const current = await admit([q], single);
  const conflict = await admit([{ ...q, opening_au_kg: 280 }], single);
  await expect(goldHandoff(conflict, registry, reference)).rejects.toThrow("Stock differs by 180 kg");
  const pkg = await goldHandoff(current, registry, reference);
  const original = new Blob([pkg.bytes]);
  const replay = await reopenGold(original, text, registry, single, previous);
  expect(replay.hash).toBe(pkg.hash);
  expect(replay.carry?.hash).toBe(pkg.carry!.hash);
  const files = unzipSync(pkg.bytes);
  expect(Object.keys(files)).toHaveLength(9);
  expect(strFromU8(files["gold_carry.toml"]!)).toBe(replay.carry!.text);
  expect(strFromU8(files["review.csv"]!).trim().split("\r\n")).toHaveLength(2);
  expect(strFromU8(files["review.csv"]!)).toContain("true,new,820,1000,180,false,F2 G2 | F3 H2");
  await expect(reopenGold(original, text, registry, sampleWindow)).rejects.toThrow("outside");
  await expect(reopenGold(original, text, registry, single, current)).rejects.toThrow("baseline");
  await expect(reopenGold(original, text, registry + "\n", single)).rejects.toThrow("does not reproduce");
  const repack = (parts: typeof files) => new Blob([zipSync(parts, { level: 0, mtime: new Date(2000, 0, 1, 12) })]);
  for (const name of Object.keys(files)) {
    const edited = repack({ ...files, [name]: strToU8(strFromU8(files[name]!) + "\n") });
    await expect(reopenGold(edited, text, registry, single)).rejects.toThrow();
    const incomplete = repack(Object.fromEntries(Object.entries(files).filter(([key]) => key !== name)));
    await expect(reopenGold(incomplete, text, registry, single)).rejects.toThrow();
  }
  for (const invalid of [new Blob(["incomplete"]), new Blob([pkg.bytes, "extra"]),
    new Blob(["x".repeat(524289)]), new Blob([zipSync(files)]), repack({ ...files, "other.csv": strToU8("x") })])
    await expect(reopenGold(invalid, text, registry, single)).rejects.toThrow();
});

test("the close calendar catches silent truncation, shifts and invalid ranges independently of both files", async () => {
  const { rows, text } = goldExample();
  const run = (data: GoldQuarter[], first = "2024Q1", last = "2025Q4") =>
    compareExports(Object.values(goldTemplates(data)).map(csv => new Blob([csv])), text, { first, last });
  for (const { period } of rows)
    await expect(run(rows.filter(q => q.period !== period))).rejects.toThrow(`Missing quarter ${period} in both`);
  await expect(run(rows.slice(1, -1))).rejects.toThrow("Missing quarter 2024Q1 in both");
  await expect(run(rows, "2024Q2", "2026Q1")).rejects.toThrow("2024Q1 in balance is outside");
  await expect(run(rows, "2023Q4", "2025Q3")).rejects.toThrow("2025Q4 in balance is outside");
  for (const period of ["", "2024", "2024q1", "2024Q0", "2024Q5", "024Q1", "2024Q1 "]) {
    await expect(run(rows, period)).rejects.toThrow("YYYYQ1");
    await expect(run(rows, "2024Q1", period)).rejects.toThrow("YYYYQ1");
  }
  await expect(run(rows, "2026Q1")).rejects.toThrow("earliest first");
  await expect(run(rows, "2024Q1", "2034Q1")).rejects.toThrow("1–40");
  expect((await run(rows.slice(0, 1), "2024Q1", "2024Q1")).entries[0]!.result.residual).toBe(-180);
  const decade = Array.from({ length: 40 }, (_, i) =>
    ({ ...rows[3]!, period: `${2024 + Math.floor(i / 4)}Q${1 + i % 4}` }));
  expect((await run(decade.reverse(), "2024Q1", "2033Q4")).entries).toHaveLength(40);
});

test("a perfect report can break the prior close, and a valid carry retains both sets of evidence", async () => {
  const { rows, text } = goldExample();
  const admit = (data: GoldQuarter[], reverse = false) => {
    const files = Object.values(goldTemplates(data)).map(s => new Blob([s]));
    const order = data.map(q => q.period).sort();
    return compareExports(reverse ? files.reverse() : files, text, { first: order[0]!, last: order.at(-1)! });
  };
  const baseline = await admit(rows);
  const once = { ...rows[4]!, period: "2026Q1", opening_au_kg: 280, closing_au_kg: 280, pack_f2_ratio: "1" };
  const broken = await admit([once]);
  expect(broken.entries[0]!.result.factors.every(f => f.matches)).toBeTrue();
  expect(broken.entries[0]!.result.review).toBeFalse();
  await expect(carryGold(baseline, broken)).rejects.toThrow(
    "Stock differs by 180 kg. Kept 2025Q4 close I9 · 100 kg. Submitted 2026Q1 opening H2 · 280 kg.");
  const fixed = { ...once, opening_au_kg: 100 };
  const submission = await admit([fixed]);
  const carry = (await carryGold(baseline, submission))!;
  expect(await carryGold(baseline, await admit([fixed], true))).toEqual(carry);
  expect(carry.hash).toBe(createHash("sha256").update(carry.text).digest("hex"));
  for (const item of [baseline, submission]) {
    for (const digest of [item.hash, item.balanceHash, item.reportedHash]) expect(carry.text).toContain(digest);
    expect(carry.text).toContain(item.entries.at(-1)!.source);
  }
  const replay = Bun.TOML.parse(carry.text) as { quarter: GoldQuarter[] };
  expect(replay.quarter).toEqual([baseline.entries.at(-1)!.q, submission.entries[0]!.q]);
  expect(submission.entries).toHaveLength(1);
  expect(submission.entries[0]!.result.residual).toBe(180);
  expect(submission.entries[0]!.result.factors.map(f => f.matches)).toEqual([true, false, false]);
  const later = await admit([{ ...once, period: "2026Q2" }]);
  expect((await carryGold(submission, later))!.close).toContain("2026Q1 close I2 · 280 kg");
  await expect(carryGold(baseline, later)).rejects.toThrow("between the kept close 2025Q4 and 2026Q2");
  await expect(carryGold(later, baseline)).rejects.toThrow("predates");
  await expect(carryGold(baseline, { ...submission, header: "different" })).rejects.toThrow("definitions");

  // A rolling window checks the prior row left behind, never the end of the kept file.
  const rolling = await admit([fixed, rows[7]!]);
  const overlap = (await carryGold(baseline, rolling))!;
  expect(overlap.close).toBe("2025Q3 close I8 · 150 kg");
  expect(overlap.open).toBe("2025Q4 opening H3 · 150 kg");
  expect((Bun.TOML.parse(overlap.text) as typeof replay).quarter.map(q => q.period))
    .toEqual(["2025Q3", "2025Q4", "2026Q1"]);
  const shifted = await admit([fixed, { ...rows[7]!, opening_au_kg: 100 }]);
  await expect(carryGold(baseline, shifted)).rejects.toThrow("2025Q4 opening H3 · 100 kg");
  expect(await carryGold(baseline, await admit([{ ...rows[0]!, opening_au_kg: 90 }]))).toBeUndefined();

  const empty = await admit([{ ...rows[7]!, closing_au_kg: 0 }]);
  await expect(carryGold(empty, submission)).rejects.toThrow("I2 · 0 kg");
  const decade = Array.from({ length: 40 }, (_, i) => ({ ...rows[3]!, opening_au_kg: 0, closing_au_kg: 0,
    period: `${2026 + Math.floor(i / 4)}Q${1 + i % 4}` }));
  const longest = (await carryGold(empty, await admit(decade)))!;
  expect((Bun.TOML.parse(longest.text) as typeof replay).quarter).toHaveLength(41);
});

test("revision checks follow each original and revised cell even when the reported ratios still match", async () => {
  const { rows, text } = goldExample();
  const admit = (quarters: GoldQuarter[], first = "2024Q1", last = "2025Q4") =>
    compareExports(Object.values(goldTemplates(quarters)).map(csv => new Blob([csv])), text, { first, last });
  const original = await admit(rows);
  const reversed = await admit(rows.toReversed().map(q => ({ ...q, pack_f1_ratio: Number(q.pack_f1_ratio).toFixed(6) })));
  expect(reversed.hash).not.toBe(original.hash);
  expect(goldRevision(original, reversed).changes.size).toBe(0);
  const corrected = await admit(rows.toReversed().map(q => q.period === "2025Q1" ? { ...q, pack_f2_ratio: "1" } : q));
  const diff = goldRevision(original, corrected);
  expect([...diff.changes]).toEqual([["2025Q1", ["Reported F2 · G5 98% → G6 100%"]]]);
  expect(diff).toMatchObject({ shared: 8, added: [], omitted: [], balanceChanges: 0,
    reportedChanges: 1, stillFlagged: 3, newlyFlagged: 0, noLongerFlagged: 1 });
  expect(goldRevision(corrected, original).newlyFlagged).toBe(1);

  // All five amounts doubled, but every ratio and the zero residual survive.
  const q = rows[3]!;
  const doubled = { ...q, resource_au_kg: 2000, grade_control_au_kg: 2000, opening_au_kg: 200,
    closing_au_kg: 200, mill_feed_au_kg: 2000 };
  const one = (row: GoldQuarter) => admit([row], row.period, row.period);
  const before = await one(q);
  const after = await one(doubled);
  const sameRatios = goldRevision(before, after);
  expect(sameRatios.balanceChanges).toBe(5);
  expect(sameRatios.reportedChanges).toBe(0);
  expect(sameRatios.changes.get(q.period)).toEqual([
    "Balance · Resource model F2 1000 kg → F2 2000 kg", "Balance · Grade control G2 1000 kg → G2 2000 kg",
    "Balance · Opening stock H2 100 kg → H2 200 kg", "Balance · Closing stock I2 100 kg → I2 200 kg",
    "Balance · Mill feed J2 1000 kg → J2 2000 kg",
  ]);
  const fine = await one({ ...q, pack_f1_ratio: "0.999999", pack_f2_ratio: "1.000001", pack_f3_ratio: "1" });
  expect(goldRevision(before, fine).changes.get(q.period)).toEqual([
    "Reported F1 · F2 100% → F2 99.9999%", "Reported F2 · G2 100% → G2 100.0001%",
    "Reported F3 · H2 99.99% → H2 100%",
  ]);
  expect(goldRevision(before, fine).newlyFlagged).toBe(0);
  const shorter = await admit(rows.slice(1), "2024Q2");
  expect(goldRevision(original, shorter)).toMatchObject({ shared: 7, stillFlagged: 3,
    noLongerFlagged: 0, omitted: ["2024Q1"], added: [] });
  expect(goldRevision(shorter, original)).toMatchObject({ shared: 7, newlyFlagged: 0, added: ["2024Q1"] });
  expect(goldRevision(before, await one(rows[0]!))).toMatchObject({ shared: 0, added: ["2024Q1"],
    omitted: ["2024Q4"], noLongerFlagged: 0, newlyFlagged: 0 });
});

test("a broken join or a bad cell withholds the whole comparison", async () => {
  const { rows, text } = goldExample();
  const { balance, reported } = goldTemplates(rows);
  const omit = (s: string) => s.split("\r\n").filter(v => !v.startsWith("2024Q4")).join("\r\n");
  for (const [a, b, reason] of [
    [balance, balance, "one reported"],
    [balance, reported.replace("2024Q4", "2025Q1"), "repeats"],
    [balance.replace("2024Q3", "2024Q4"), reported, "repeats"],
    [omit(balance), reported, "Missing balance for 2024Q4"],
    [balance, omit(reported), "Missing reported ratios for 2024Q4"],
    [omit(balance), omit(reported), "Missing quarter"],
    [balance.replace("220,100,1120", "221,100,1120"), reported, "Balance H3"],
    [balance.replace("1200,100,220", "1200,100,1300"), reported, "positive"],
    [balance.replace("2024Q1", "2024Q5"), reported, "quarter"],
    [balance.replace("1000,1200", "1.1,1200"), reported, "resource_au_kg"],
    [balance.replace("1200,100", ",100"), reported, "grade_control_au_kg"],
    [balance.replace("220,900", "220,-1"), reported, "mill_feed_au_kg"],
    [balance, reported.replace("0.98", "0.9800001"), "F2_metal_au"],
    [balance, reported.replace("1.1111", "=1+1"), "F2_metal_au"],
    [balance, reported.replace("F3_metal_au@v1", "F3_metal_au@v2"), "header"],
    [balance.replace("Example Ridge", "Another mine"), reported, "site"],
    [balance.replace("North pit", "South pit"), reported, "stream"],
    [balance, reported.replace("open_pit_standard", "custom"), "site_profile"],
    [balance, reported.replace("project_100_pct", "equity"), "ownership_basis"],
    [balance, reported + "\r\n", "columns"],
    [balance, reported.split("\r\n")[0]!, "1–40"],
    [balance, "x".repeat(65537), "64 KiB"],
    [balance + (balance.split("\r\n")[1]! + "\r\n").repeat(33), reported, "1–40"],
  ] as const)
    await expect(compareExports([new Blob([a]), new Blob([b])], text, sampleWindow)).rejects.toThrow(reason);
});

test("an inventory-only explanation is falsifiable and never rewrites a stock observation", () => {
  const { rows } = goldExample();
  const start = Object.freeze(rows[0]!);
  expect(goldFinding(start, 15)).toContain("support <b>400 kg</b>");
  expect(start.closing_au_kg).toBe(220);
  expect(goldFinding(rows[5]!, 75)).toContain("support <b>0 kg</b>");
  expect(goldFinding({ ...rows[5]!, mill_feed_au_kg: 1001 }, 75)).toContain("1 kg unexplained");
  expect(goldFinding(rows[4]!, 63)).not.toContain("independent survey");
});

test("the next gold quarter carries stock and preserves supplied ratios independently", () => {
  const { text, rows } = goldExample();
  const inputs: Record<string, string> = { model: "1000", call: "1200", closing: "220",
    mill: "900", f1: "1.2", f2: "1", f3: "1" };
  function append(changes: Record<string, string>) {
    const { text: sheet } = nextGoldQuarter(text, rows.at(-1)!.closing_au_kg, k => changes[k] ?? inputs[k]!);
    expect(sheet.startsWith(text)).toBeTrue();
    const { quarter: all } = Bun.TOML.parse(sheet) as { quarter: GoldQuarter[] };
    expect(all.slice(0, -1)).toEqual(rows);
    expect(all.at(-1)!.opening_au_kg).toBe(100);
    return assessGold(all.at(-1)!);
  }
  const both = append({});
  expect(both.residual).toBe(-180);
  expect(both.masked).toBeTrue();
  expect(both.factors.map(f => f.matches)).toEqual([true, false, true]);
  const balanced = append({ mill: "1080" });
  expect(balanced.residual).toBe(0);
  expect(balanced.masked).toBeFalse();
  expect(balanced.factors.map(f => f.matches)).toEqual([true, true, false]);
  expect(append({ mill: "0", f2: "0" }).composite).toBe("0");
  for (const [k, v] of [["f1", "1.0000001"], ["f2", "1e2"], ["f3", "-1"], ["call", "0"],
    ["model", ""], ["mill", "1000000000"], ["closing", "1300"], ["closing", "1301"],
    ["model", "1.1"], ["mill", "900\n[[quarter]]"]] as const)
    expect(() => append({ [k]: v })).toThrow();
});

test("gold compares the reported ratios separately from the mill balance and offset", () => {
  for (const html of [review(), review(true)]) {
    expect(html).toContain('href="#gold">Synthetic case · Find the 180 kg gap');
  }
  const { rows, lines } = goldExample();
  expect(lines).toEqual([15, 27, 39, 51, 63, 75, 87, 98]);
  const results = rows.map(assessGold);
  expect(results.map(r => r.residual)).toEqual([-180, 0, 0, 0, 0, 100, -95, 0]);
  expect(results.map(r => r.masked)).toEqual([true, false, false, false, false, true, false, false]);
  expect(results.map(r => r.review)).toEqual([true, false, false, false, true, true, true, false]);
  expect(results[0]!.factors.map(f => f.percent)).toEqual(["120", "83.333333", "100"]);
  expect(results.flatMap(r => r.factors.map(f => f.matches)).flatMap((v, i) => v ? [] : [i])).toEqual([13]);
  // Exactly 500 bp and 1 bp are inclusive. A small step over either limit matters.
  expect(results[2]!.factors[0]!.outside).toBeFalse();
  expect(assessGold({ ...rows[2]!, grade_control_au_kg: 1051 }).factors[0]!.outside).toBeTrue();
  expect(results[3]!.factors[2]!.matches).toBeTrue();
  expect(assessGold({ ...rows[3]!, pack_f3_ratio: "0.999899" }).factors[2]!.matches).toBeFalse();
  for (const target of ["tests/recon/gold_pack.toml", "registries/ffactors.toml"]) {
    expect(() => goldExample(name => {
      const bytes = readFileSync(resolve(root, name));
      if (name === target) bytes[0] = 0;
      return bytes;
    })).toThrow("Recheck the gold worksheet");
  }
});

test("North Mara reconciles to displayed USD per ounce sold and keeps the printed gap separate", () => {
  const a = mara[0].values, b = mara[1].values;
  const bridge = costBridge(a, b);
  expect(bridge.printed).toBe(1285);
  expect(bridge.rates).toEqual([1280, 93000 / 37]);
  expect(bridge.change).toBeCloseTo(45640 / 37, 10);
  expect(bridge.gap).toBeCloseTo(1905 / 37, 10);
  // FACT. Independent 80-digit reader, repro/barrick/waterfall_census.py (E877).
  const known = {
    C: [683.120262086, 372.988276819, 1052.707763670],
    T: [26.377236947, 21.708320280, 31.551304310],
    g: [1028.721443289, 933.421828646, 1127.314722448],
    R: [63.402106095, 38.649517671, 91.932705452],
    B: [-73.326389466, -158.553935943, -0.552076130],
    S: [-494.781145438, -629.254085969, -375.829607490],
  } as const;
  expect(bridge.effects).toHaveLength(6);
  for (const { key, amount, low, high } of bridge.effects) {
    const [value, lower, upper] = known[key];
    expect(amount).toBeCloseTo(value, 8);
    expect(low).toBeCloseTo(lower, 8);
    expect(high).toBeCloseTo(upper, 8);
  }
  const testGrade = costBridge(a, { ...b, grade: 1.98 });
  expect(testGrade.rates).toEqual(bridge.rates);
  for (const { key, amount } of testGrade.effects) {
    const shift = key === "g" ? -174.218507139 : key === "B" ? 174.218507139 : 0;
    expect(amount - known[key][0]).toBeCloseTo(shift, 8);
  }
  expect(costBridge(a, a).effects.every(e => e.amount === 0 && e.low <= 0 && e.high >= 0)).toBeTrue();
  for (const bad of [{ sold: 0 }, { grade: 0 }, { recovery: NaN }, { produced: 0 }, { cost: 5 }])
    expect(() => costBridge(a, { ...b, ...bad })).toThrow();
  expect(costSources().map(p => [p.quarter, p.kind, p.bytes])).toEqual([
    ["2025Q2", "aisc_reconciliation", 41599], ["2025Q2", "mine_stats", 107135],
    ["2026Q2", "aisc_reconciliation", 49738], ["2026Q2", "mine_stats", 131296],
  ]);
});

test("the North Mara gross cost check fits in 2025 and misses even allowing for rounding in 2026", () => {
  // FACT. QTD!A19 and the respective AISC footnotes A35 and A32 (E819, E826).
  expect(salesTest(mara[0])).toEqual({ low: 49500, high: 50500, impliedLow: 49031, impliedHigh: 49654, overlaps: true });
  expect(salesTest(mara[1])).toEqual({ low: 36500, high: 37500, impliedLow: 35761, impliedHigh: 36082, overlaps: false });
  for (const html of [review(), review(true)]) {
    expect(html).toContain("35,761–36,082 oz");
    expect(html).toContain("36,500–37,500 oz");
    expect(html).toContain("Q2 2026!M5:M19, M21, A32");
    for (const file of costSources()) expect(html).toContain(file.sha256);
  }
});

test("Q2 stated-share results separate the four Nevada mines from their group", () => {
  // FACT. scripts/oracle/share_census.py, original Q2 sheets only, excluding regions (E826).
  const outcomes = salesRows.flatMap(site => site.periods.flatMap((point, i) => {
    if (!point) return [];
    return [{ site: site.name, group: site.aggregate, year: mara[i]!.year, ...salesRange(point, site) }];
  }));
  expect(outcomes.filter(x => x.group).map(x => x.site)).toEqual(["Nevada Gold Mines", "Nevada Gold Mines"]);
  for (const year of [2025, 2026]) expect(outcomes.filter(x => x.year === year && !x.group)).toHaveLength(8);
  expect(outcomes.filter(x => !x.overlaps).map(x => [x.site, x.year, x.low - x.impliedHigh]))
    .toEqual([["North Mara", 2026, 418]]);
  const carlin = { gross: 429, sold: 166, rate: 1589 };
  expect(salesRange(carlin, { num: 123, den: 200 })).toEqual({
    low: 165500, high: 166500, impliedLow: 165792, impliedHigh: 166285, overlaps: true,
  });
  // The exact lower endpoint is 29,500 + 500/541 oz. Outward display
  // rounding would turn this miss into a spurious one-point overlap.
  const edge = salesRange({ gross: 10, sold: 29, rate: 270 }, { num: 21, den: 25 });
  expect(edge.impliedLow).toBe(edge.high);
  expect(edge.overlaps).toBeFalse();
  expect(salesRange(carlin, { num: 1, den: 1 }).overlaps).toBeFalse();
  for (const rate of [0, -1, 1589.5, Number.MAX_SAFE_INTEGER])
    expect(() => salesRange({ ...carlin, rate }, { num: 123, den: 200 })).toThrow();
});

test("North Mara checks each cost entry even when a line swap or offset keeps both totals intact", () => {
  // FACT. Original AISC sheets Q2 2025!P5:P18 and Q2 2026!M5:M17.
  const amounts = [[84, -19, -2, 0, 0, -9, 54, 0, 0, 11, 0, 1, -2, 64],
    [117, -23, -1, 0, -15, 78, 0, 0, 17, 0, 1, -3, 93]];
  for (const i of [0, 1] as const) {
    const entries = costColumn(i).map(({ line, row }) => ({ label: line.label, amount: amounts[i]![row - 5]! }));
    expect(reconcileCosts(i, entries)).toEqual(i ? { sum: 93, lines: 11 } : { sum: 64, lines: 12 });
    expect(entries.filter(e => e.label === "Non-controlling interests").map(e => e.amount))
      .toEqual(i ? [-15, -3] : [-9, -2]);
    expect(() => reconcileCosts(i, entries.slice(1))).toThrow();
    const offsets = entries.map((e, j) => ({ ...e, amount: e.amount + (j === 1 ? -1 : j === 2 ? 1 : 0) }));
    expect(() => reconcileCosts(i, offsets)).toThrow(/cost line [PM]6/);
    entries[2]!.label = i ? "By-product credits" : "Costs allocated to by-products";
    expect(() => reconcileCosts(i, entries)).toThrow(/cost line [PM]7/);
  }
});

test("seven same-period filing pairs exclude the annual report and keep the Q3 row move", () => {
  const pins = pairs();
  expect(pins).toHaveLength(7);
  expect(review().match(/Inferred publication date /g)).toHaveLength(7);
  expect(review(true).match(/Filing date /g)).toHaveLength(7);
  expect(pins.map((p) => p.table)).toEqual([5, 4, 4, 5, 5, 5, 5]);
  expect(pins.map((p) => p.row)).toEqual([17, 17, 17, 17, 17, 17, 16]);
  for (const { book, filing, period } of pins) {
    expect(book.quarter).toBe(period);
    expect(filing.release).toBe(period);
    expect(filing.file).toStartWith("aga");
    for (const file of [book, filing]) {
      expect(file.sha256).toMatch(/^[0-9a-f]{64}$/);
      expect(file.bytes).toBeGreaterThan(0);
      expect(file.url).toStartWith("https://");
    }
  }
});

test("correction restores supply evidence without turning a mix assumption into an assay", () => {
  const before = shift(29, 50);
  expect(before).toEqual({ survey: 103, residual: -3, code: "FMINE-REF-101" });
  expect(decision(29, 50)).not.toContain("US$");
  for (let rich = 0; rich <= 100; rich++) {
    const s = shift(30, rich);
    expect(s.residual).toBe(0);
    expect(s.retained).toBe(100 + rich * 3);
    expect(s.feed! + s.retained!).toBe(500);
    expect(s.above).toBe(rich >= 34);
    expect(s.closingUSD).toBe(1500);
  }
  expect(shift(29, 50)).toEqual(before);
  for (const rich of [NaN, -1, 1.2, 101]) expect(() => shift(30, rich)).toThrow();
  expect(() => shift(28 as 29, 50)).toThrow("Unknown survey revision");
});

test("whole-lot bounds match the synthetic native recovery card including ties", () => {
  const bytes = readFileSync(resolve(root, "tests/decisions/stockpile_holdback.toml"));
  expect(new Bun.CryptoHasher("sha256").update(bytes).digest("hex")).toBe("3dd7969a33ba15bae0819153d7b44d4142a5f01922d19e4b6c65268ff36654b0");
  expect(holdbacks(85)).toEqual([
    { held: "None", recovery: "66.32–89.30%", grams: "91.6–133.6", verdict: "Uncertain" },
    { held: "Base pile", recovery: "40.00–80.00%", grams: "19.6–57.6", verdict: "Misses" },
    { held: "Marginal pad", recovery: "67.78–89.60%", grams: "90–127.2", verdict: "Uncertain" },
    { held: "High-grade pocket", recovery: "85.45–94.29%", grams: "73.6–82.4", verdict: "Meets" },
  ]);
  expect(holdbacks(80)[1]?.verdict).toBe("Uncertain");
  expect(holdbacks(86)[3]?.verdict).toBe("Uncertain");
  expect(holdbacks(95).every((r) => r.verdict === "Misses")).toBeTrue();
  expect(pocketResult(85)).toContain("Every blend meets the 85% target");
  expect(pocketResult(86)).toContain("Some blends miss the 86% target");
  expect(pocketResult(95)).toContain("Every blend misses the 95% target");
});

test("only the time-proved record and scoring rules may reach either page", () => {
  const { rows, digest } = frozen();
  expect(rows.map((r) => r.site)).toEqual(["Carlin", "Pueblo Viejo", "Veladero"]);
  for (const html of [review(), review(true)]) {
    expect(html).toContain(digest);
    for (const r of rows) expect(html).toContain(r.point);
    expect(html).not.toContain("candidate.csv");
  }
  for (const changed of ["forecasts.csv", "manifest.toml", "rules.toml", "rules.sha256", "record.sha256", "rules.tsr", "record.tsr"]) {
    expect(() => frozen((name) => {
      const bytes = readFileSync(resolve(root, "forecasts/q1-2027", name));
      if (name === changed) bytes[0] = bytes[0]! ^ 1;
      return bytes;
    })).toThrow(changed.endsWith(".tsr") ? "Timestamp proof changed" : "Forecast or scoring rules changed");
  }
});

test("interval scores keep zeros, both boundaries and six decimal places", () => {
  for (const y of ["1", "1.5", "2"]) expect(score("1", "2", y)).toEqual({ covered: true, value: "1" });
  expect(score("1", "2", "0")).toEqual({ covered: false, value: "11" });
  expect(score("1", "2", "2.000001").value).toBe("1.00001");
  expect(score("0", "0", "0").value).toBe("0");
  expect(quantity(micro("1000.100000"))).toBe("1000.1");
  for (const v of ["", "-1", "3e1", ".5", "1,000", "0.0000001", "0000000000", "NaN"])
    expect(() => score("1", "2", v)).toThrow();
  expect(() => score("2", "1", "1")).toThrow();
});
