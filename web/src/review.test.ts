import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { frozen, pairs, review } from "./review";
import { decision, holdbacks, micro, pocketResult, quantity, score, shift } from "./reconciliation";

const root = resolve(import.meta.dir, "../..");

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
