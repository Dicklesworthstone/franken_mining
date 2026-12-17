// FACT (E877). Two original Barrick Q2 releases, North Mara 84% attributable
// gold. Each cost is USD millions, each sales/production figure is koz. The
// public build carries these transcriptions, never the issuer's workbooks.
export const mara = [
  {
    year: 2025, column: "P", totalRow: 18, rateRow: 23, footnote: "A35", gross: 84, grossRate: 1430,
    costHash: "1cbd6b739a276d64e4752ebbc67c369720ccb8eec16845a4858dccd04fd6d178",
    mineHash: "599864f9958b5a109530c321e9481fa7d59c53ed2c730be96f51035390a2d822",
    values: { cost: 64, sold: 50, printed: 1292, tonnesKt: 698, grade: 3.16, recovery: .88, produced: 62, lines: 12 },
  },
  {
    year: 2026, column: "M", totalRow: 17, rateRow: 21, footnote: "A32", gross: 117, grossRate: 2736,
    costHash: "66515a4ae4305de130b72fa1a3a78bf6aa51ac5a10350fc43732bb621c6d0e99",
    mineHash: "cf0d3f4fea9c96f967c138d0aca549f4ff4f4a233bd2c5946c4035bf96c3df8e",
    values: { cost: 93, sold: 37, printed: 2577, tonnesKt: 688, grade: 1.80, recovery: .85, produced: 35, lines: 11 },
  },
] as const;

type Inputs = Record<keyof typeof mara[0]["values"], number>;
const names = { g: "Processed grade", C: "Total AISC", R: "Recovery", T: "Tonnes processed",
  B: "Metal balance", S: "Sold ÷ produced" } as const;

// INFERENCE (E819, E826, fmine-public::aisc::implied_ounces). Apply the
// registered 21/25 only to gross cost of sales. Compare integer cross-products
// before rounding the implied interval out to whole ounces for the reader.
export function salesTest(p: typeof mara[number]) {
  const minCost = 1_000_000 * 21 * (2 * p.gross - 1), maxCost = 1_000_000 * 21 * (2 * p.gross + 1);
  const minRate = 25 * (2 * p.grossRate - 1), maxRate = 25 * (2 * p.grossRate + 1);
  const low = p.values.sold * 1000 - 500, high = p.values.sold * 1000 + 500;
  return { low, high, impliedLow: Math.floor(minCost / maxRate), impliedHigh: Math.ceil(maxCost / minRate),
    overlaps: minCost <= high * maxRate && maxCost >= low * minRate };
}

// DESIGN. Keep the conservative display rounding bounds from E877, including
// half a million dollars per signed cost component, even a displayed zero.
function endpoint(p: Inputs) {
  if (!Number.isInteger(p.lines) || p.lines <= 0 || !Number.isFinite(p.printed) || p.printed <= 0)
    throw Error("Check the original cost rows and rate.");
  function edge(side: -1 | 0 | 1) {
    const cost = p.cost + side * p.lines / 2, sold = p.sold + side / 2;
    const tonnes = p.tonnesKt + side / 2, grade = p.grade + side / 200, recovery = p.recovery + side / 200;
    const produced = p.produced + side / 2;
    if (![cost, sold, tonnes, grade, recovery, produced].every(x => Number.isFinite(x) && x > 0) || recovery > 1)
      throw Error("The published inputs do not support a positive factor range.");
    // A ratio's lower edge uses the numerator low and denominator high.
    const balance = 31.1034768 * produced /
      ((p.tonnesKt - side / 2) * (p.grade - side / 200) * (p.recovery - side / 200));
    return { rate: 1000 * cost / (p.sold - side / 2),
      factors: { g: grade, C: cost, R: recovery, T: tonnes, B: balance, S: sold / (p.produced - side / 2) } };
  }
  return { low: edge(-1), mid: edge(0), high: edge(1) };
}

function mean(a: number, b: number) {
  return a === b ? a : (b - a) / Math.log1p((b - a) / a);
}

// INFERENCE (E877). Log-mean Divisia decomposition of costs per ounce
// sold. The difference to the printed change remains outside all six effects.
export function costBridge(first: Inputs, last: Inputs) {
  const a = endpoint(first), b = endpoint(last);
  const weight = mean(a.mid.rate, b.mid.rate);
  const w0 = mean(a.low.rate, b.low.rate), w1 = mean(a.high.rate, b.high.rate);
  const effects = (Object.keys(names) as (keyof typeof names)[]).map(key => {
    const sign = key === "C" ? 1 : -1;
    const amount = sign * weight * Math.log(b.mid.factors[key] / a.mid.factors[key]);
    const left = sign * Math.log(b.low.factors[key] / a.high.factors[key]);
    const right = sign * Math.log(b.high.factors[key] / a.low.factors[key]);
    const ends = [left * w0, left * w1, right * w0, right * w1];
    if (![amount, ...ends].every(Number.isFinite)) throw Error("Invalid cost comparison.");
    return { key, name: names[key], amount, low: Math.min(...ends), high: Math.max(...ends) };
  });
  const printed = last.printed - first.printed;
  const change = b.mid.rate - a.mid.rate;
  if (Math.abs(effects.reduce((s, e) => s + e.amount, 0) - change) > 1e-8)
    throw Error("Effects do not reconcile to the recomputed change.");
  return { rates: [a.mid.rate, b.mid.rate] as const, printed, change, gap: printed - change, effects };
}

export function usd(value: number, decimals = 2) {
  const digits = Math.abs(value).toLocaleString("en-US", { minimumFractionDigits: decimals, maximumFractionDigits: decimals });
  return (value < 0 ? "−$" : "$") + digits;
}

// DESIGN. Only grade changes in this illustration. The reported production,
// sales and costs stay fixed, so the implied metal balance must move as well.
export function gradeTest(hundredths: number) {
  const first = mara[0].values, last = mara[1].values;
  const grade = hundredths / 100;
  const base = costBridge(first, last), trial = costBridge(first, { ...last, grade });
  const effect = (bridge: typeof base, key: "g" | "B") => bridge.effects.find(e => e.key === key)!.amount;
  const shift = effect(trial, "g") - effect(base, "g");
  const message = !shift ? "This is the published grade." :
    `${usd(Math.abs(shift))}/oz moves from ${shift < 0 ? "grade to metal balance" : "metal balance to grade"}.`;
  return `Hold production, sales and costs fixed. At ${grade.toFixed(2)} g/t, the grade effect is ${usd(effect(trial, "g"))}/oz and metal balance is ${usd(effect(trial, "B"))}/oz. ` +
    `${message} The recomputed increase stays at ${usd(trial.change)}/oz.`;
}
