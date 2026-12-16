import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { frozen, goldExample, pairs, review } from "./review";
import { assessGold, goldFinding, nextGoldQuarter, type GoldQuarter } from "./gold";
import { decision, holdbacks, micro, pocketResult, quantity, score, shift } from "./reconciliation";

const root = resolve(import.meta.dir, "../..");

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
