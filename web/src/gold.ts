// DESIGN. Exact browser check of the open_pit_standard gold worksheet only.
// Keep the supplied ratios independent, including when a measurement changes.
import { micro, quantity } from "./reconciliation";

export type GoldQuarter = {
  period: string;
  resource_au_kg: number;
  grade_control_au_kg: number;
  opening_au_kg: number;
  closing_au_kg: number;
  mill_feed_au_kg: number;
  pack_f1_ratio: string | number;
  pack_f2_ratio: string | number;
  pack_f3_ratio: string | number;
};

const scale = 1_000_000n;
const abs = (v: bigint) => v < 0n ? -v : v;

export function assessGold(q: GoldQuarter) {
  const { resource_au_kg: resource, grade_control_au_kg: call, opening_au_kg: opening,
    closing_au_kg: closing, mill_feed_au_kg: mill } = q;
  const delivery = call + opening - closing;
  if (![resource, call, opening, closing, mill].every(n => Number.isSafeInteger(n) && n >= 0 && n <= 999_999_999)
      || !resource || !call || delivery <= 0) {
    throw Error("Use whole kilograms with positive resource, grade control and expected delivery.");
  }
  // One basis point of absolute difference for the pack, 500 bp from unity for review.
  // The source and registry pins in review.ts bind both thresholds. Round only for display.
  function factor(n: bigint, d: bigint, supplied: number | string) {
    const pack = micro(String(supplied));
    const matches = abs(n * scale - pack * d) <= 100n * d;
    const outside = abs(n - d) * 20n > d;
    return { n, d, matches, outside, reported: quantity(pack * 100n),
      percent: quantity((100n * scale * n + d / 2n) / d) };
  }
  const f1 = factor(BigInt(call), BigInt(resource), q.pack_f1_ratio);
  const f2 = factor(BigInt(mill), BigInt(delivery), q.pack_f2_ratio);
  const f3 = factor(f1.n * f2.n, f1.d * f2.d, q.pack_f3_ratio);
  const factors = [f1, f2, f3];
  return { delivery, residual: mill - delivery, factors, composite: f3.percent,
    masked: f1.outside && f2.outside && !f3.outside,
    review: factors.some(f => !f.matches || f.outside) };
}

const signed = (n: number) => (n < 0 ? "−" : n > 0 ? "+" : "") + Math.abs(n).toLocaleString("en-US");
const formulas = ["Grade control ÷ model", "Mill ÷ expected", "F1 × F2"];

export function goldFinding(q: GoldQuarter, line: number) {
  const r = assessGold(q);
  const differences = r.factors.flatMap((f, i) => f.matches ? [] : [`F${i + 1}`]);
  const measures = r.residual !== 0
    ? "Check the stock surveys, mill measurements and timing before assigning a cause."
    : "Mill feed balances against expected delivery.";
  return `<p class="micro">${q.period} · Worksheet line ${line} · ${r.review ? "Review" : "Inside review limits"}</p>
    <div class="flow">
      <div>Composite F3<b>${r.composite}%</b></div>
      <div>Expected at mill<b>${r.delivery.toLocaleString("en-US")} kg</b></div>
      <div>Mill feed<b>${q.mill_feed_au_kg.toLocaleString("en-US")} kg</b></div>
      <div>Mill − expected<b>${signed(r.residual)} kg</b></div>
    </div>
    <p>${r.masked ? "<strong>Offsetting deviations.</strong> The two stages move in opposite directions and bring F3 inside the review band. " : ""}${measures}</p>
    <p>${differences.length ? `<strong>${differences.join(", ")} mismatch.</strong> Check the reported formula and period against the worksheet.` : "All three reported ratios reproduce within tolerance."}</p>
    <table aria-label="Reported and calculated gold ratios"><thead><tr><th>Factor</th><th>Calculated</th><th>Reported</th><th>Check</th></tr></thead>
    <tbody>${r.factors.map((f, i) => `<tr><th scope="row">F${i+1}<small>${formulas[i]}</small></th>
      <td>${f.percent}%${f.outside ? "<small>Outside band</small>" : ""}</td>
      <td>${f.reported}%</td><td>${f.matches ? "Match" : "<strong>Mismatch</strong>"}</td></tr>`).join("")}</tbody></table>
    <p class="note">Model ${q.resource_au_kg.toLocaleString("en-US")} kg. Grade control ${q.grade_control_au_kg.toLocaleString("en-US")} kg + opening stock ${q.opening_au_kg.toLocaleString("en-US")} kg − closing stock ${q.closing_au_kg.toLocaleString("en-US")} kg = ${r.delivery.toLocaleString("en-US")} kg expected.</p>`;
}
