// DESIGN. Browser exercise matching the two-lot case in xtask/tests/forecast_plant_outcome.rs.
// The retained mix is a witness, never an observation. Survey correction arrives at tick 30.
export function shift(asOf: 29 | 30, rich: number) {
  if (asOf !== 29 && asOf !== 30) throw Error("Unknown survey revision");
  if (!Number.isInteger(rich) || rich < 0 || rich > 100) throw Error("Invalid dry tonnes");
  const receipt = 125 * (1 - 0.2);
  const balance = 100 + receipt - 100;
  const survey = asOf === 29 ? 103 : 100;
  const residual = balance - survey;
  if (Math.abs(residual) > 1) return { survey, residual, code: "FMINE-REF-101" } as const;
  const retained = (balance - rich) + rich * 4;
  const feed = 100 + receipt * 4 - retained;
  return {
    survey, residual, retained, feed, above: retained >= balance * 2,
    closingUSD: (1000 + 2000) * balance / (100 + receipt),
  } as const;
}

export function decision(at: 29 | 30, rich: number) {
  const result = shift(at, rich);
  if (result.code) return `<strong>Hold the close · ${result.code}</strong><p>Survey ${result.survey} t. Dispatch and belt each imply 100 t. Both residuals are −3 t, outside the 1 t tolerance. Withhold the inventory value and the supply forecast. Check the survey boundary and time.</p>`;
  return `<strong>Mass agrees · Grade still uncertain</strong>
  <p>Survey ${result.survey} t. Both residuals are 0 t. With ${rich} t of the richer lot left, the pile holds <b>${result.retained} g</b> (${(result.retained / 100).toFixed(2)} g/t), ${result.above ? "at or above" : "below"} the 2 g/t threshold. The mill would have received <b>${result.feed} g</b>.</p>
  <p>Weighted-average cost leaves <b>US$${result.closingUSD.toLocaleString("en-US")}</b> on the pile. ${result.feed === 250 ? "This split fits the assumed 250 g transfer to the mill." : "This split conflicts with the assumed 250 g transfer. Recheck the parcel record."} Keep the next blend decision open.</p>`;
}

// DESIGN. The synthetic worksheet assumes additive recovery and no replacement.
// The tested lot always recovers a higher fraction. More untested metal
// therefore lowers the percentage even as it increases recovered grams.
const pocketName = "High-grade pocket";
export function holdbacks(target: number) {
  if (!Number.isInteger(target) || target < 0 || target > 100) throw Error("Invalid recovery target");
  const lots = [
    { name: "Base pile", tested: true, low: 80, high: 80 },
    { name: "Marginal pad", tested: false, low: 4, high: 4 * 2 },
    { name: pocketName, tested: false, low: 15 * 3, high: 16 * 4 },
  ];
  return [undefined, ...lots].map((held) => {
    const tested = held?.tested ? 0 : 80;
    const other = lots.filter((lot) => !lot.tested && lot !== held);
    const low = other.reduce((sum, lot) => sum + lot.low, 0);
    const high = other.reduce((sum, lot) => sum + lot.high, 0);
    // Integer hundredths of a gram. Compare before rounding the display.
    const worst = tested * 90 + high * 40, best = tested * 95 + low * 80;
    return {
      held: held?.name ?? "None",
      recovery: `${(worst / (tested + high)).toFixed(2)}–${(best / (tested + low)).toFixed(2)}%`,
      grams: `${(tested * 90 + low * 40) / 100}–${(tested * 95 + high * 80) / 100}`,
      verdict: worst >= target * (tested + high) ? "Meets" : best < target * (tested + low) ? "Misses" : "Uncertain",
    };
  });
}

export function pocketResult(target: number) {
  const pocket = holdbacks(target).find((r) => r.held === pocketName)!;
  const outcome = pocket.verdict === "Meets" ? "Every blend meets" :
    pocket.verdict === "Misses" ? "Every blend misses" : "Some blends miss";
  return `Holding back the high-grade pocket gives ${pocket.recovery} recovery. ${outcome} the ${target}% target.`;
}

// The frozen record and score use exact millionths of a thousand ounces.
export function micro(value: string) {
  if (!/^\d{1,9}(\.\d{1,6})?$/.test(value)) throw Error("Enter a non-negative number with up to six decimals.");
  const [whole, fraction = ""] = value.split(".");
  return BigInt(whole!) * 1_000_000n + BigInt(fraction.padEnd(6, "0"));
}

export function quantity(n: bigint) {
  return `${n / 1_000_000n}.${String(n % 1_000_000n).padStart(6, "0")}`.replace(/\.?0+$/, "");
}

export function score(lower: string, upper: string, outcome: string) {
  const lo = micro(lower), hi = micro(upper), y = micro(outcome);
  if (hi < lo) throw Error("Reversed bounds");
  const miss = y < lo ? lo - y : y > hi ? y - hi : 0n;
  return { covered: miss === 0n, value: quantity(hi - lo + 10n * miss) };
}
