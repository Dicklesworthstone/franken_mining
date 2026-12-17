// DESIGN (bd-226.3). Two pinned, two-state USD exercises. A uniform fee
// shifts every study outcome equally, so it never changes the response to
// a signal. Reprice the fixed responses, including the cost of waiting.
import { escape } from "./html";

type Model = {
  action: { id: string; label: string }[];
  state: { id: string; weight: string }[];
  payoff: { action: string; state: string; value: string }[];
  signal: { id: string }[];
  likelihood: { signal: string; state: string; probability: string }[];
  information_option: [{ test_cost: string; delay_cost: string; delay_days: number }];
  robustness?: [{ radius: string }];
  downside_limit?: [{ floor: string; max_breach_probability: string }];
  valuation_basis: string;
};

// These two models have whole percentage probabilities, whole-dollar
// conditional means and joint masses in basis points. Keep ties exact.
function exact(n: number) {
  if (!Number.isSafeInteger(n)) throw Error("Recheck the study model's monetary or probability scale.");
  return n;
}

function percent(ratio: string) {
  const [a, b] = ratio.split("/").map(Number);
  return exact(100 * a! / b!);
}

export function studyTerms(model: Model) {
  const [option] = model.information_option;
  const weights = model.state.map(s => percent(s.weight));
  const mean = (values: number[], w = weights[0]!) =>
    exact((values[0]! * w + values[1]! * (100 - w)) / 100);
  const actions = model.action.map(a => {
    const values = model.state.map(s =>
      exact(Number(model.payoff.find(p => p.action === a.id && p.state === s.id)?.value)));
    return { label: a.label, values, mean: mean(values) };
  }).sort((a, b) => b.mean - a.mean);

  // Compare the joint value of each action on the same signal. Dividing
  // by the signal mass would not affect the winner.
  const events = model.signal.flatMap(signal => {
    const chances = model.state.map(s => percent(model.likelihood.find(l =>
      l.signal === signal.id && l.state === s.id)!.probability));
    const joint = (values: number[]) =>
      values.reduce((sum, v, i) => sum + v * weights[i]! * chances[i]!, 0);
    const best = actions.reduce((a, b) => joint(a.values) > joint(b.values) ? a : b);
    return best.values.map((value, i) => ({ value, state: i, chance: chances[i]!,
      mass: weights[i]! * chances[i]!, response: best.label }));
  });
  const conditional = weights.map((_, i) =>
    exact(events.reduce((sum, e) => sum + (e.state === i ? e.value * e.chance : 0), 0) / 100));
  const fee = exact(Number(option.test_cost)), delay = exact(Number(option.delay_cost));
  const gross = mean(conditional);
  const common = { fee, delay, days: option.delay_days, basis: model.valuation_basis, gross,
    tie: gross - delay - actions[0]!.mean, actions, responses: events.filter(e => e.state === 0).map(e => e.response) };
  if (model.robustness) {
    // Loulo has unit distance between regimes. A linear mean reaches
    // its minimum at one end of this weight interval.
    const r = percent(model.robustness[0].radius);
    const worst = (v: number[]) => Math.min(mean(v, weights[0]! - r), mean(v, weights[0]! + r));
    return { ...common, stress: { gross: worst(conditional), immediate: Math.max(...actions.map(a => worst(a.values))) } };
  }
  const [limit] = model.downside_limit!;
  const cap = percent(limit.max_breach_probability), floor = exact(Number(limit.floor));
  // A payoff exactly on the floor still passes. Only an increase past
  // that fee moves the event into the breach population.
  const thresholds = events.map(e => ({ fee: e.value - delay - floor, mass: e.mass })).sort((a, b) => a.fee - b.fee);
  let mass = 0;
  const ceiling = thresholds.find(t => (mass += t.mass) > cap * 100)!.fee;
  return { ...common, risk: { cap, floor, thresholds, ceiling } };
}

export type Study = ReturnType<typeof studyTerms> & {
  file: string; name: string; text: string; source: string; signals: string[]; assumptions: string;
};

export function quote(s: Study, raw: string) {
  if (!/^\d{1,9}$/.test(raw)) throw Error("Enter the full study fee in whole USD, using 1–9 digits without commas.");
  const fee = Number(raw), total = fee + s.delay, net = s.gross - total;
  const delta = net - s.actions[0]!.mean;
  const text = s.text.replace(`test_cost = "${s.fee}"`, `test_cost = "${fee}"`);
  const breach = "risk" in s ? s.risk.thresholds.reduce((sum, t) => sum + (fee > t.fee ? t.mass : 0), 0) / 100 : undefined;
  const stressed = "stress" in s ? s.stress.gross - total : undefined;
  return { fee, total, net, delta, text, breach, stressed };
}

const dollars = (n: number) => (n < 0 ? "−" : "") + "$" + Math.abs(n).toLocaleString("en-US");

export function studyResult(s: Study, q: ReturnType<typeof quote>) {
  const verdict = q.delta > 0 ? "Study first" : q.delta < 0 ? "Act now" : "Both choices tie";
  const compare = (n: number) => n > 0 ? "ahead of" : n < 0 ? "behind" : "tied with";
  const screen = "risk" in s
    ? `<b>Downside check.</b> At this fee the modeled chance of falling below ${dollars(s.risk.floor)} is
      <b>${q.breach}%</b>. The study ${q.breach! > s.risk.cap ? "fails" : "passes"} the ${s.risk.cap}% limit.
      It passes through a fee of ${dollars(s.risk.ceiling)}. The economic tie comes earlier.`
    : `<b>Stress check.</b> Shift up to 20 percentage points between cost scenarios.
      With the same responses, the study’s worst mean is ${dollars(q.stressed!)},
      ${compare(q.stressed! - s.stress.immediate)} ${dollars(s.stress.immediate)} for the best immediate choice.`;
  return `<p class="micro">${escape(s.name)} · Assumed inputs · Uncalibrated</p>
    <h3>${verdict} <span>· ${dollars(Math.abs(q.delta))} difference in expected value</span></h3>
    <div class="flow">
      <div>Best immediate NPV<b>${dollars(s.actions[0]!.mean)}</b></div>
      <div>Study fee<b>${dollars(q.fee)}</b></div>
      <div>${s.days} days of delay<b>${dollars(s.delay)}</b></div>
      <div>NPV after both costs<b>${dollars(q.net)}</b></div>
    </div>
    <p><b>Best immediate choice.</b> ${escape(s.actions[0]!.label)}. The study yields ${dollars(s.gross)}
      before costs. At a fee of <b>${dollars(s.tie)}</b> the choices tie on expected value with delay fixed.</p>
    <p>${screen}</p>
    <p><b>If you study first</b><br>${s.responses.map((r, i) => escape(s.signals[i]!) + " → " + escape(r)).join("<br>")}</p>
    <p class="note">${escape(s.assumptions)} ${escape(s.basis)}</p>
    <p class="citation">${escape(s.source)}<code>Source PDF SHA-256 ${s.text.match(/# SHA-256 ([a-f0-9]{64})/)![1]}</code></p>`;
}
