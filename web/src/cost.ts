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

// FACT (E826). Original Q2 sheets only. Include nonzero operating non-controlling
// interests. Regional totals require member weighting. NGM includes four mines.
function sale(column: string, labelRow: number, interest: number, gross: number, sold: number, rate: number) {
  return { column, labelRow, interest, gross, sold, rate };
}
type Sale = ReturnType<typeof sale>;
function subject(name: string, num: number, den: number, first: Sale | null, last: Sale | null) {
  return { name, num, den, periods: [first, last] as const, aggregate: name === "Nevada Gold Mines" };
}
const maraSales = subject("North Mara", 21, 25,
  sale("P", 19, -9, mara[0].gross, mara[0].values.sold, mara[0].grossRate),
  sale("M", 19, -15, mara[1].gross, mara[1].values.sold, mara[1].grossRate));
export const salesRows = [
  maraSales,
  subject("Bulyanhulu", 21, 25, sale("R", 20, -7, 64, 31, 1722), sale("N", 20, -11, 100, 45, 1854)),
  subject("Loulo-Gounkoto", 4, 5, null, sale("K", 16, -41, 254, 86, 2352)),
  subject("Tongon", 897, 1000, sale("Q", 18, -7, 74, 28, 2397), null),
  subject("Pueblo Viejo", 3, 5, sale("J", 12, -72, 267, 93, 1715), sale("H", 10, -74, 304, 108, 1683)),
  subject("Carlin", 123, 200, sale("C", 5, -138, 429, 166, 1589), sale("C", 5, -152, 524, 173, 1856)),
  subject("Cortez", 123, 200, sale("D", 6, -89, 294, 107, 1687), sale("D", 6, -111, 381, 104, 2267)),
  subject("Turquoise Ridge", 123, 200, sale("E", 7, -66, 216, 75, 1761), sale("E", 7, -67, 221, 82, 1657)),
  subject("Phoenix", 123, 200, sale("F", 8, -18, 92, 28, 2033), sale("F", 8, -11, 104, 27, 2343)),
  subject("Nevada Gold Mines", 123, 200, sale("G", 9, -312, 1031, 376, 1685), sale("G", 9, -341, 1232, 386, 1961)),
];

// INFERENCE (E819, E826, fmine-public::aisc::implied_ounces). Apply the
// registered share only to gross cost of sales. Compare integer cross-products
// before rounding the implied interval out to whole ounces for the reader.
export function salesRange({ gross, sold, rate }: Pick<Sale, "gross" | "sold" | "rate">, { num, den }: { num: number; den: number }) {
  const minCost = 1_000_000 * num * (2 * gross - 1), maxCost = 1_000_000 * num * (2 * gross + 1);
  const minRate = den * (2 * rate - 1), maxRate = den * (2 * rate + 1);
  const low = sold * 1000 - 500, high = sold * 1000 + 500;
  if (num > den || ![num, den, gross, sold, rate, maxCost, high * maxRate].every(n => Number.isSafeInteger(n) && n > 0))
    throw Error("Check ownership, cost of sales, ounces and rate.");
  return { low, high, impliedLow: Math.floor(minCost / maxRate), impliedHigh: Math.ceil(maxCost / minRate),
    overlaps: minCost <= high * maxRate && maxCost >= low * minRate };
}

export function salesTest(p: typeof mara[number]) {
  return salesRange({ gross: p.gross, sold: p.values.sold, rate: p.grossRate }, maraSales);
}

// FACT. Original Q2 2025!P5:P18 and Q2 2026!M5:M17, USD millions.
// Preserve both occurrences of non-controlling interests and each separate
// by-product definition. A missing row is neither a zero nor a comparable.
function line(name: string, label: string, first: number | null, last: number | null, total = false) {
  return { name, label, amounts: [first, last] as const, total };
}
export const cashCosts = line("Total cash costs", "Total cash costs", 54, 78, true);
export const sustaining = line("Sustaining capital", "Minesite sustaining capital expenditures", 11, 17);
export const totalCosts = line("Total AISC", "All-in sustaining costs", mara[0].values.cost, mara[1].values.cost, true);
export const costLines = [
  line("Gross cost of sales", "Cost of sales applicable to gold production", mara[0].gross, mara[1].gross),
  line("Depreciation", "Depreciation", -19, -23),
  line("By-product credits", "By-product credits", -2, null),
  line("Costs allocated to by-products", "Costs allocated to by-products", null, -1),
  line("Non-recurring items", "Non-recurring items", 0, null),
  line("Other", "Other", 0, 0),
  line("Other owners · cash costs", "Non-controlling interests", -9, -15),
  cashCosts,
  line("General and administrative", "General & administrative costs", 0, 0),
  line("Exploration and evaluation", "Minesite exploration and evaluation costs", 0, 0),
  sustaining,
  line("Sustaining leases", "Sustaining capital leases", 0, 0),
  line("Rehabilitation", "Rehabilitation - accretion and amortization (operating sites)", 1, 1),
  line("Other owners · sustaining", "Non-controlling interests", -2, -3),
  totalCosts,
];

export function costColumn(period: 0 | 1) {
  const lines = costLines.filter(l => l.amounts[period] !== null);
  let sum = 0;
  return lines.map((l, i) => {
    const amount = l.amounts[period]!;
    if (!l.total) sum += amount;
    else if (sum !== amount) throw Error("Signed cost lines do not reconcile.");
    return { line: l, row: i + 5, amount };
  });
}

// DESIGN. A matching subtotal can conceal offsetting changes. Check every
// signed entry in sheet order, including zeros and repeated labels.
export function reconcileCosts(period: 0 | 1, actual: { label: string | undefined; amount: number }[]) {
  const expected = costColumn(period);
  if (actual.length !== expected.length) throw Error("Incomplete North Mara cost column.");
  let sum = 0, lines = 0;
  for (const [i, { line, row, amount }] of expected.entries()) {
    const cell = actual[i]!;
    if (cell.label !== line.label || cell.amount !== amount || (line.total && cell.amount !== sum))
      throw Error(`Check Q2 ${mara[period].year} cost line ${mara[period].column}${row}.`);
    if (!line.total) { sum += cell.amount; lines++; }
  }
  return { sum, lines };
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
