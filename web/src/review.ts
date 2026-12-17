import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { escape, repo } from "./layout";
import { cashCosts, costBridge, costColumn, costLines, gradeTest, mara, salesRange, salesRows, salesTest,
  sustaining, totalCosts, usd } from "./cost";
import { assessGold, goldFinding, type GoldQuarter } from "./gold";
import { goldTemplates, sampleWindow } from "./gold-exports";
import { quote, studyResult, studyTerms, type Study } from "./study";
import { decision, holdbacks, micro, pocketResult } from "./reconciliation";

const root = resolve(import.meta.dir, "../..");
// FACT. Pin the proof, worksheets and source registers cited by both copies.
// Moving main must not change what an already downloaded review points to.
const source = `${repo}/blob/b56c5fbb1810ca48173302945ac67cdb4dca0984`;
const record = "forecasts/q1-2027";
const proof = `${source}/docs/delivery/GATE-TOUCH-06.md`;
const periods = ["2025Q1", "2025Q2", "2025Q3", "2025Q4", "2026Q1", "2026Q2", "2026Q3"];

type Pin = { file: string; sha256: string; bytes: number; published_at: string; published_at_basis: string };
function registry(issuer: string) {
  return Bun.TOML.parse(readFileSync(resolve(root, "registries/sources", issuer + ".toml"), "utf8"));
}

export function costSources() {
  const books = registry("barrick") as { url_prefix: string; source: (Pin & { quarter: string; kind: string; path: string })[];
    share: { subject: string; num: number; den: number }[] };
  for (const site of salesRows) {
    const [share, ...other] = books.share.filter(s => s.subject === site.name);
    if (other.length || share?.num !== site.num || share.den !== site.den) throw Error(`Recheck ${site.name} ownership.`);
  }
  return mara.flatMap(({ year, column, totalRow, rateRow, costHash, mineHash, footnote }) => {
    const pin = (kind: string, hash: string, locator: string) => {
      const [book, ...others] = books.source.filter(b => b.quarter === year + "Q2" && b.kind === kind);
      if (!book || others.length || book.sha256 !== hash)
        throw Error(`Recheck North Mara Q2 ${year} ${kind} before changing the source.`);
      return { ...book, url: books.url_prefix + book.path, locator };
    };
    return [pin("aisc_reconciliation", costHash,
      `Q2 ${year}!${column}5:${column}${totalRow + 2}, ${column}${rateRow}, ${footnote}`),
      pin("mine_stats", mineHash, "QTD!A19 · Minestats3!H2:H3, H12, H18:H20")];
  });
}

export function pairs() {
  const books = registry("barrick") as { url_prefix: string; source: (Pin & { quarter: string; kind: string; path: string })[] };
  const filings = registry("anglogold_ashanti") as { html: (Pin & { release: string; url: string })[] };
  const matches = periods.map((period) => {
    const [book, ...others] = books.source.filter((s) => s.quarter === period && s.kind === "mine_stats");
    const [filing, ...extra] = filings.html.filter((s) => s.release === period && s.file.startsWith("aga"));
    if (!book || !filing || others.length || extra.length) throw Error(`Ambiguous source pair ${period}`);
    const row = period === "2026Q3" ? 16 : 17;
    const table = ["2025Q2", "2025Q3"].includes(period) ? 4 : 5;
    return { period, book: { ...book, url: books.url_prefix + book.path }, filing, row, table };
  });
  // FACT. The seven zero differences apply only to these exact pairs and locators.
  const inputs = matches.map((p) => [p.period, p.book.sha256, p.row, p.filing.sha256, p.table].join("/")).join("\n");
  if (createHash("sha256").update(inputs).digest("hex") !== "2bc75cfc923168c59557590c9d6b919784909617ca2f8b71d216f692f84631a1")
    throw Error("Recheck Kibali production before publishing revised sources");
  return matches;
}

// FACT. Same length framing as fmine-calib/src/record.rs. The timestamp proof
// belongs to this exact digest. A candidate or a new cohort cannot inherit it.
export function frozen(read = (name: string) => readFileSync(resolve(root, record, name))) {
  const frame = (tag: string, ...parts: Buffer[]) => {
    const hash = createHash("sha256").update(tag + "\n");
    for (const part of parts) hash.update(`${part.byteLength}\n`).update(part);
    return hash.digest("hex");
  };
  const csv = read("forecasts.csv"), manifest = read("manifest.toml");
  const digest = frame("FMREC1", manifest, csv), rules = frame("FMRUL1", read("rules.toml"));
  if (digest !== "571253d215ab8a8e33a9638dddd38296a29189b2f153c55e670f3b3efd0c3d4e" ||
      digest !== read("record.sha256").toString().trim() || rules !== read("rules.sha256").toString().trim() ||
      rules !== (Bun.TOML.parse(manifest.toString()) as { rules_sha256: string }).rules_sha256) throw Error("Forecast or scoring rules changed");
  // xtask forecast-record-verify verifies the TSA chain and proof order. Here
  // require exactly those two verified binary responses before claiming a date.
  const proofHash = (name: string) => createHash("sha256").update(read(name)).digest("hex");
  if (proofHash("record.tsr") !== "8286f95b3e42daeebe30e1911e0c9ebe7a756eb148376cc650b9f819b21ccdfa" ||
      proofHash("rules.tsr") !== "eea282b74f1efed941a5fc23efd0e0a5cff6dc8e8ec4bbf6290011ffd7fe2f0a")
    throw Error("Timestamp proof changed");
  const rows = csv.toString().trim().split("\n").slice(1).map((line) => {
    const [site, target, point, lo, hi, flag] = line.split(",");
    if (!site || target !== "production" || flag !== "true" || !point || !lo || !hi ||
        micro(lo) > micro(point) || micro(point) > micro(hi)) throw Error("Invalid forecast");
    return { site, point, lo, hi };
  });
  return { digest, rows };
}

function variances(values: number[], caption: string) {
  return `<figure class="variances"><figcaption>${caption}</figcaption>${values.map((v, i) =>
    `<div><span>${["Tonnes", "Gold grade", "Gold ounces"][i]}</span><i aria-hidden="true"><b style="width:${Math.abs(v) / 0.30}%;${v > 0 ? "left:50%" : "right:50%;background:var(--sky)"}"></b></i><strong>${v > 0 ? "+" : "−"}${Math.abs(v).toFixed(1)}%</strong></div>`
  ).join("")}<small>−15% <span>Reference</span> +15%</small></figure>`;
}

function report(name: string, locator: string, digest: string) {
  return `<div class="citation">Barrick · ${name} technical report · 27 Feb 2026 · ${locator} · <a href="${proof}">Calculation record</a><code>SHA-256 ${digest}</code></div>`;
}

function publicCases() {
  const { html } = registry("newmont") as { html: (Pin & { url: string })[] };
  const newmont = html.find((p) => p.file === "nem-20251231.htm");
  if (newmont?.sha256 !== "5626c01aca3dc561cc18c886d8aad11cab5f96d68b44fdb8e3a78a89b2beb8dc")
    throw Error("Recheck the Newmont ownership reference");
  return `<div class="cases">
  <section id="kibali">
    <p class="micro">01 / DRC · AngloGold Ashanti 45%</p><h2>Kibali</h2>
    <p>Truck counts and grade control indicated more tonnes at a lower grade than the planned open-pit blocks. The two differences largely cancelled in the gold total.</p>
    ${variances([12.8, -12.7, -1.5], "Truck-based estimate vs surveyed block depletion")}
    <p><b>Geology</b> Would the same pattern survive a cut by bench and destination? The report describes dilution close to expectations. These figures alone cannot establish ore loss.</p>
    <p><b>One check to pursue</b> In the 2024 row of Table 15-27, dividing mill check-out ounces by the grade-control call gives a ratio 6.16 percentage points above the printed factor. Ask which adjustments apply before treating it as an error.</p>
    ${report("Kibali", "Tables 15-24 and 15-27, pp. 206, 208", "12dc4972e13079a1b8a25ab2771a6d02c19b8d83924aefe23cff71513475d07e")}
    <a class="next" href="#partners">Compare both partners’ figures ↓</a>
  </section>
  <section id="pueblo-viejo">
    <p class="micro">02 / Dominican Republic · Newmont 40%</p><h2>Pueblo Viejo</h2>
    <p>Stockpiles supplied <strong>70.58%</strong> of crusher feed by mass. A direct comparison of pit deliveries with mill feed could mix ore from different periods.</p>
    ${variances([-4.5, 3.4, -1.2], "Mill check-out vs grade-control call to the mill")}
    <p><b>Metallurgy</b> Which parcels came back off the pile? The report associates its largest variances with local grade variability in stockpiles.</p>
    <p><b>One check to pursue</b> Closing stocks minus opening stocks plus reclaim implies 4,559.5 thousand tonnes added if there were no other movements. Check that inference against haul records and surveys before using it in the next blend forecast.</p>
    ${report("Pueblo Viejo", "Table 15-10, p. 221", "6e82b9582a50ef2bf665bb495ac7733f803f4fe73fa0aec907a09b2b9c3dfd1f")}
    <details class="screen"><summary>Check Newmont’s interest</summary><a href="${escape(newmont.url)}">Newmont 2025 Form 10-K</a> · HTML table 13, row 11. Ownership alone cannot establish a common accounting basis.<code>SHA-256 ${newmont.sha256}</code></details>
    <a class="next" href="#shift">Replay a stockpile dispute ↓</a>
  </section></div>
  <p class="note">Both charts use 2025 figures before allocating ownership shares. Kibali covers open-pit ore only. Each bar shows (comparison ÷ reference − 1) × 100, using each published column separately. Reclaim share uses stocks to crusher ÷ actual crusher feed. Both sites already reconcile production.</p>`;
}

function costReview(offline: boolean) {
  const a = mara[0].values, b = mara[1].values;
  const { rates, printed, change, gap, effects } = costBridge(a, b);
  const volume = salesTest(mara[1]);
  const oz = (v: number) => v.toLocaleString("en-US");
  const limit = Math.max(...effects.map(e => Math.abs(e.amount)));
  const rows = effects.map(({ key, name, amount, low, high }) => {
    const width = 50 * Math.abs(amount) / limit;
    const range = usd(Math.floor(low * 100) / 100) + " to " + usd(Math.ceil(high * 100) / 100);
    return `<tr data-effect="${key}"><th scope="row">${name}</th>
      <td class="cost-bar" aria-hidden="true"><i class="${amount < 0 ? "decrease" : "increase"}" style="width:${width}%;${amount < 0 ? "right" : "left"}:50%"></i></td>
      <td>${amount > 0 ? "+" : ""}${usd(amount)}</td><td>${range}${low <= 0 && high >= 0 ? " · Sign not determined" : ""}</td></tr>`;
  }).join("");
  const sources = costSources().map(p => `<div><a href="${escape(p.url)}" target="_blank" rel="noopener noreferrer">${escape(p.file)}</a>
    · ${escape(p.locator)}<code>SHA-256 ${p.sha256}</code></div>`).join("");
  return `<section class="review-page" id="north-mara">
    <p class="micro">North Mara · Barrick 84% · Q2 2025 to Q2 2026</p>
    <h2>What explains the ${usd(printed, 0)} rise per ounce?</h2>
    <p>Barrick reported all-in sustaining costs (AISC) of ${usd(a.printed, 0)} and ${usd(b.printed, 0)} per attributable gold ounce sold.
      Lower grade has the largest estimated effect, but its range overlaps that of total AISC. Sales rose relative to production, offsetting part of the increase.</p>
    <div class="flow cost-rates">${mara.map(({ year, values: v }, i) =>
      `<div>Q2 ${year} · Recomputed<b>${usd(rates[i]!)}/oz</b>${usd(v.cost, 0)}m ÷ ${v.sold},000 oz sold</div>`).join("")}
      <div>Recomputed change<b>+${usd(change)}/oz</b>Six effects below</div>
      <div>Change in rate gap<b>+${usd(gap)}/oz</b>Outside the six effects</div>
    </div>
    <p class="note">The printed rate exceeded cost divided by sales by ${usd(a.printed - rates[0])}/oz in 2025 and ${usd(b.printed - rates[1])}/oz in 2026.
      The totals alone cannot explain the difference.</p>
    <p id="cost-sales"><b>Which sales volume did finance use?</b> At 84%, Q2 2026 gross cost of sales of ${usd(mara[1].gross, 0)}m and
      ${usd(mara[1].grossRate, 0)}/oz imply ${oz(volume.impliedLow)}–${oz(volume.impliedHigh)} oz after rounding.
      Reported sales of ${b.sold},000 oz allow ${oz(volume.low)}–${oz(volume.high)} oz.
      The ranges ${volume.overlaps ? "overlap" : "do not overlap"}. The same test ${salesTest(mara[0]).overlaps ? "passes" : "fails"} in Q2 2025.
      Request unrounded sales and the basis of each rate before inferring an error.
      <a class="screen" href="#cost-evidence">Compare the mines and trace the cost lines ↓</a></p>
    <table><thead><tr><th scope="col">Effect</th><th aria-hidden="true"></th><th scope="col">USD/oz sold</th><th scope="col">Rounding range</th></tr></thead>
      <tbody>${rows}</tbody></table>
    <p class="note">Processed tonnes fell from ${a.tonnesKt},000 to ${b.tonnesKt},000, grade from ${a.grade.toFixed(2)} to ${b.grade.toFixed(2)} g/t,
      recovery from ${a.recovery * 100}% to ${b.recovery * 100}% and production from ${a.produced},000 to ${b.produced},000 oz.
      Metal balance compares production with recovered gold implied by tonnes, grade and recovery.</p>
    <div class="cost-test">
      <h3>What if the processed grade were different?</h3>
      <div class="screen" data-interactive hidden>
        <label for="cost-grade">Illustrative Q2 2026 grade</label>
        <input type="range" min="162" max="198" step="1" value="198" id="cost-grade" autocomplete="off">
        <button type="button" class="btn" id="cost-filed">Use 1.80 g/t</button>
        <button type="button" class="btn" id="cost-higher">Try +10%</button>
      </div>
      <p><b>Illustration · </b><span id="cost-trial" aria-live="polite">${gradeTest(198)}</span></p>
      <p><b>Ask metallurgy</b> for feed assays and opening and closing gold in circuit. The arithmetic alone cannot establish cause.</p>
    </div>
    <p class="note">Public calculation · The log-mean method splits the recomputed change without ordering the effects.
      Ranges allow half a displayed unit per input. The AISC breakdown allows US$0.5m per component (12 then 11).
      Only the separate cost-of-sales check applies the share to a gross amount.</p>
    <div class="cost-sources" id="cost-sources">${sources}</div>
    ${offline ? `<div class="screen" data-interactive hidden><label for="cost-books">Recheck all four original workbooks locally</label>
      <input id="cost-books" type="file" accept=".xlsx" multiple autocomplete="off"></div>
      <output id="cost-status" aria-live="polite">Reference calculation. Local workbooks have not been checked.</output>` :
      `<p class="screen"><a href="/mine-review.html" download="FrankenMining-review.html">Save the offline review</a> to check all four original workbooks locally.</p>`}
    <div data-interactive hidden class="actions screen">
      <label><input id="cost-only" type="checkbox" autocomplete="off"> Print only North Mara</label>
      <button class="btn" id="cost-print" type="button">Print or save PDF</button>
    </div>
  </section>`;
}

function costEvidence() {
  const mines = { fits: 0, total: 0 }, groups = { fits: 0, total: 0 };
  const volume = (oz: number) => (oz / 1000).toFixed(3);
  const rows = salesRows.map(site => {
    const count = site.aggregate ? groups : mines;
    const share = 100 * site.num / site.den;
    const values = site.periods.map((point, i) => {
      if (!point) {
        if (site.name === "Loulo-Gounkoto" && i === 0) return "<td>Withheld · A43</td>";
        if (site.name === "Tongon" && i === 1) return "<td>No column</td>";
        throw Error(`Check missing sales evidence for ${site.name}.`);
      }
      const { column, labelRow, gross, sold, rate } = point;
      const { year, totalRow, footnote } = mara[i]!;
      const { impliedLow, impliedHigh, overlaps, low, high } = salesRange(point, site);
      count.total++;
      if (overlaps) count.fits++;
      return `<td${overlaps ? "" : ' class="exception"'}><details>
        <summary>${overlaps ? "" : "Check · "}${sold} / ${volume(impliedLow)}–${volume(impliedHigh)}
          <span>${column} · A${labelRow}</span></summary>
        <div class="screen">${overlaps ? "Ranges overlap" : "Ranges do not overlap"}. Reported sales allow
          ${low.toLocaleString("en-US")}–${high.toLocaleString("en-US")} oz.
          Gross cost of sales ${usd(gross, 0)}m × ${share}% ÷ ${usd(rate, 0)}/oz gives the implied volume before rounding.
          <code>Q2 ${year}!${column}5, ${column}${totalRow - 8}, ${column}${totalRow + 1}, ${column}${totalRow + 2}, ${footnote} · QTD!A${labelRow}</code>
        </div></details></td>`;
    }).join("");
    return `<tr${site.aggregate ? ' class="subtotal"' : ""}><th scope="row">${site.name} · ${share}%</th>${values}</tr>`;
  }).join("");
  const columns = [costColumn(0), costColumn(1)];
  const millions = (amount: number) => amount < 0 ? "−" + Math.abs(amount) : String(amount);
  const lines = costLines.map(l => {
    const [a, b] = l.amounts;
    const cells = columns.map((entries, i) => {
      const entry = entries.find(e => e.line === l);
      return entry ? `<td>${millions(entry.amount)} <span>${mara[i]!.column}${entry.row}</span></td>` : "<td>—</td>";
    }).join("");
    const change = a === null || b === null ? "—" :
      (b > a ? "+" : "") + millions(b - a) + (Math.abs(b - a) <= 1 ? "†" : "");
    return `<tr${l.total ? ' class="subtotal"' : ""}><th scope="row">${l.name}</th>${cells}<td>${change}</td></tr>`;
  }).join("");
  const increase = ({ amounts: [a, b] }: typeof cashCosts) => {
    if (a === null || b === null) throw Error("Both cost lines are required.");
    return b - a;
  };
  const cash = increase(cashCosts), total = increase(totalCosts);
  const gap = salesTest(mara[1]);
  return `<section class="review-page" id="cost-evidence">
    <p class="micro">Barrick · Original Q2 releases · Gold cost of sales</p>
    <h2>Was North Mara the only exception?</h2>
    <p><b>${mines.fits} of ${mines.total} mine checks fit.</b> At North Mara in Q2 2026, the implied volume falls at least
      ${gap.low - gap.impliedHigh} oz short of reported sales after allowing for rounding.
      We checked Nevada Gold Mines separately (${groups.fits}/${groups.total} fit) because its total includes four of these mines.</p>
    <p class="note">Reported sales (±0.5 thousand oz) / range implied by gross cost and rate, in thousands of attributable ounces.
      Each pair gives the AISC column and Mine Stats QTD ownership cell. <span class="screen">Select a result to see the calculation.</span></p>
    <table class="volume-checks"><thead><tr><th scope="col">Mine · share</th><th scope="col">Q2 2025 · sold / implied</th>
      <th scope="col">Q2 2026 · sold / implied</th></tr></thead><tbody>${rows}</tbody></table>
    <p class="note">We checked columns with a nonzero operating adjustment for other owners. Three 2025 regions need separate weights.
      AISC rows for gross cost, interest, sales and rate are 5/10/19/20 in 2025 and 5/9/18/19 in 2026. See footnotes A35 and A32 respectively.</p>
    <h3>Where did North Mara’s ${usd(total, 0)}m increase come from?</h3>
    <p>Cash costs rose ${usd(cash, 0)}m. The remaining ${usd(total - cash, 0)}m came from items below that subtotal.
      Sustaining capital rose by ${usd(increase(sustaining), 0)}m. The displayed adjustment for other owners offsets part of that rise.</p>
    <table class="signed-costs"><thead><tr><th scope="col">Signed amounts · USD millions</th><th scope="col">Q2 2025</th>
      <th scope="col">Q2 2026</th><th scope="col">Change</th></tr></thead><tbody>${lines}</tbody></table>
    <p class="note">† Sign not determined. Each displayed amount allows ±$0.5m and each difference ±$1m.
      A dash means the row was absent or the label changed. Subtotals include the preceding adjustments.
      <a href="#cost-sources">See the four original workbooks and hashes in the brief.</a></p>
    <div data-interactive hidden class="actions screen">
      <label><input id="cost-both" type="checkbox" autocomplete="off"> Print only the brief and supporting page</label>
      <button class="btn" id="evidence-print" type="button">Print both pages</button>
    </div>
  </section>`;
}

function partnerCheck() {
  const link = (pin: Pin & { url: string }, issuer: string, locator: string) => {
    const basis = pin.published_at_basis.startsWith("INFERENCE:") ? "Inferred publication date" : "Filing date";
    return `<div data-bytes="${pin.bytes}" data-hash="${pin.sha256}"><a href="${escape(pin.url)}" target="_blank" rel="noopener noreferrer">${issuer} ↗</a> · ${locator}<small>${escape(pin.file)} · ${basis} ${escape(pin.published_at)}</small><code>SHA-256 ${pin.sha256}</code></div>`;
  };
  return `<section id="partners">
    <p class="micro">03 / Joint venture · Public filings</p><h2>Would the partners agree?</h2>
    <p>Barrick and AngloGold Ashanti each report a 45% share of Kibali. We compared the current quarter’s attributable gold produced in thousands of ounces. All <strong>7 of 7</strong> pairs agree at published precision from Q1 2025 through Q3 2026.</p>
    <p class="note">That verifies a narrow comparison. The two reports may share upstream data. Agreement says nothing about physical accuracy, costs, dividends or the remaining interest. Independent human review is still open.</p>
    <div class="screen">
    <p>Open a quarter to see both source locations. Save the original workbook and filing as linked. <span data-interactive hidden>Select the two unmodified files together to recalculate locally. Only these exact public files are accepted. Nothing is uploaded.</span></p>
    <div class="pairs">${pairs().map(({ period, book, filing, row, table }) =>
      `<details data-row="${row}" data-table="${table}"><summary>${period.slice(4)} ${period.slice(0,4)} <span>Reference Δ 0 koz</span></summary>
      ${link(book, "Barrick Mine Stats", `QTD!C${row}`)}
      ${link(filing, "AngloGold Ashanti 6-K", `Table ${table}, row 9, current-quarter column`)}
      <label data-interactive hidden>Recheck ${period} locally <input type="file" autocomplete="off" multiple accept=".xlsx,.htm,.html"></label><output aria-live="polite"></output></details>`
    ).join("")}</div></div>
    <p class="print">Source locators · <a href="${source}/registries/sources/barrick.toml">Mine Stats</a> QTD!C17 (C16 in Q3 2026) and <a href="${source}/registries/sources/anglogold_ashanti.toml">AngloGold Ashanti 6-K</a> table 5 (4 in Q2 and Q3 2025), row 9, current-quarter column. Both registers list file hashes.</p>
  </section>`;
}

function exercise() {
  return `<section id="shift"><p class="micro">04 / Synthetic shift · Browser calculation</p><h2>Can finance close the pile?</h2>
    <p>Two lots, one reclaim. A survey correction arrives after the first review. Revisit either moment with just the evidence available then.</p>
    <div class="flow">
      <div>Opening<b>100 dry t</b>1 g/t · US$1,000</div>
      <div>Receipt<b>+100 dry t</b>4 g/t · US$2,000</div>
      <div>Reclaim<b>−100 dry t</b>Belt confirms mass</div>
      <div>Expected close<b>100 dry t</b>Mix unknown</div>
    </div>
    <p class="note">The receipt and reclaim each weigh 125 wet tonnes at 20% moisture. The receipt comes first. The exercise uses 100% project ownership and a weighted-average cost per dry tonne.</p>
    <div class="workbench">
      <div class="screen" hidden data-interactive>
        <fieldset><legend>Evidence available</legend>
        <label><input type="radio" name="asof" value="29"> First survey · 103 t</label>
        <label><input type="radio" name="asof" value="30" checked> Correction · 100 t</label></fieldset>
        <label class="blend">Richer lot left on pile <b id="mix-label" aria-hidden="true">50 dry t</b>
          <input id="mix" type="range" min="0" max="100" value="50" step="1"></label>
      </div>
      <div class="first-state">${decision(29, 50)}</div>
      <div id="decision" aria-live="polite">${decision(30, 50)}</div>
    </div>
    <p><b>What changes the decision?</b> Every split from 100 to 400 g of contained gold fits the corrected mass. The range crosses the grade threshold. A traceable reclaim sequence or a representative assay could narrow it. The correction never changes the earlier decision.</p>
    <p class="note"><a href="${source}/crates/xtask/tests/forecast_plant_outcome.rs#L716">Inspect the native stockpile test</a> · <a href="/#plant">Explore the plant</a> · <a href="/#ledger">Follow the costs</a></p>
    <div id="holdback">
      <h3>Would you trade gold for a higher recovery rate?</h3>
      <p>Consider a separate synthetic shift. <b id="pocket" aria-live="polite">${pocketResult(85)}</b> The holdback reduces gold recovered that shift by 18–51.2 g compared with using all the feed.</p>
      <div class="screen">
        <p class="note">The tested pile holds 80 g of gold at 90–95% recovery. The marginal pad holds 4–8 g and the high-grade pocket 45–64 g, both at 40–80% recovery. The model adds recoveries with no replacement feed. A blending interaction would invalidate the comparison.</p>
        <div hidden data-interactive><label for="target">Recovery target</label> <output id="target-label" for="target">85%</output>
          <input type="range" id="target" min="60" max="95" value="85"></div>
        <table><thead><tr><th>Hold back</th><th>Recovery</th><th>Gold (g)</th><th id="threshold">At 85%</th></tr></thead>
        <tbody>${holdbacks(85).map((r) => `<tr><th scope="row">${r.held}</th><td>${r.recovery}</td><td>${r.grams}</td><td data-result="${r.verdict}">${r.verdict}</td></tr>`).join("")}</tbody></table>
        <p class="note">“Meets” requires every admitted blend to reach the target. “Misses” means all fall short. Compare with the <a href="${source}/tests/decisions/stockpile_holdback.toml">original worksheet</a>.</p>
        <code>fmine decide recovery-bounds tests/decisions/stockpile_holdback.toml --format markdown</code>
      </div>
      <p class="print">Assumes additive recovery and no replacement feed. <a href="${source}/tests/decisions/stockpile_holdback.toml">Read the synthetic worksheet</a>.</p>
    </div>
  </section>`;
}

// FACT. These are the synthetic CLI inputs at c6306c2b. The public proof revision
// used for partner disclosures predates this worksheet. Ship its actual bytes.
export function goldExample(read = (name: string) => readFileSync(resolve(root, name))) {
  const worksheet = read("tests/recon/gold_pack.toml");
  const sha = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");
  const sheetHash = sha(worksheet);
  const registry = read("registries/ffactors.toml");
  const registryHash = sha(registry);
  if (sheetHash !== "8123538dd8e29fc095e27faa120878e883100a7210bd16496ddc69cc68de5343"
    || registryHash !== "57c092af10a6e8a8bf953911f7f516e775d7abcabd8e7502017fe1c3b38e5f70") {
    throw Error("Recheck the gold worksheet and factor definitions against recon run before publishing.");
  }
  const text = worksheet.toString("utf8");
  const { quarter } = Bun.TOML.parse(text) as { quarter: GoldQuarter[] };
  const lines = text.split("\n").flatMap((s, i) => s === "[[quarter]]" ? [i + 1] : []);
  return { text, rows: quarter, lines, sheetHash, registryHash, registry: registry.toString("utf8") };
}

function exportExercise(rows: GoldQuarter[], offline: boolean) {
  const { balance, reported } = goldTemplates(rows);
  const revised = goldTemplates(rows.map(q => q.period === "2025Q1" ? { ...q, pack_f2_ratio: "1" } : q));
  // DESIGN. The next export starts from the original workbook. This reintroduces
  // last quarter's reporting error on a different row alongside a new exception.
  const next = goldTemplates([...rows, { ...rows[0]!, period: "2026Q1",
    opening_au_kg: rows.at(-1)!.closing_au_kg, pack_f2_ratio: "1" }]);
  // DESIGN. Separate exercise. Keep the reported figures fixed while changing
  // only the opening observation. A standalone report can agree on every ratio.
  const isolated = { ...rows[4]!, period: "2026Q1", opening_au_kg: 280, closing_au_kg: 280, pack_f2_ratio: "1" };
  const single = goldTemplates([isolated]);
  const carried = goldTemplates([{ ...isolated, opening_au_kg: rows.at(-1)!.closing_au_kg }]);
  return `<div class="screen" id="gold-import" hidden data-interactive>
    <h3>Do the two spreadsheets agree?</h3>
    <p class="sample-only">The files list quarters in opposite orders. Correct one reported figure. Did the correction survive the next close?</p>
    <div class="actions">
      ${offline ? '<button class="btn go" type="button" id="stream-start">Check a coded stream</button>' :
        '<a class="btn" download="FrankenMining-review.html" href="/mine-review.html">Check a coded stream offline ↓</a>'}
      <button class="btn go" type="button" id="pair-sample">Compare sample files</button>
      <button class="btn" type="button" id="pair-revised">Try sample G5 at 100%</button>
      <button class="btn" type="button" id="pair-follow">Check next close</button>
      <button type="button" class="btn" id="pair-clear" hidden>Return to original example</button>
    </div>
    <details id="stock-exercise"><summary>Can three matching ratios hide a stock discrepancy?</summary>
      <p>In this separate 2026Q1 example, the new balance opens and closes at 280 kg. Check the quarter on its own,
      then compare it with the corrected sample’s 2025Q4 close. The last step changes only the opening figure in a separate copy.</p>
      <div class="actions">
        <button class="btn" type="button" id="stock-alone">Check quarter alone</button>
        <button class="btn" type="button" id="stock-check">Check against prior close</button>
        <button class="btn" type="button" id="stock-aligned">Try 100 kg opening</button>
      </div>
      <div class="actions">
        <a download="opening-280.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(single.balance)}">Opening at 280 kg ↓</a>
        <a download="opening-100.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(carried.balance)}">Opening at 100 kg ↓</a>
        <a download="quarter-reported.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(single.reported)}">Shared report ↓</a>
      </div>
    </details>
    <details id="pair-local"><summary>${offline ? "Edit and recheck the two CSV files or reopen a ZIP" : "Inspect the sample files or repeat offline"}</summary>
      <div class="actions sample-only">
        <a download="balance.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(balance)}">Balance CSV ↓</a>
        <a download="reported.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(reported)}">Reported ratios CSV ↓</a>
        <a download="revised.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(revised.reported)}">Reported with G5 at 100% ↓</a>
        <a download="next-balance.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(next.balance)}">Next balance ↓</a>
        <a download="next-reported.csv" href="data:text/csv;charset=utf-8,${encodeURIComponent(next.reported)}">Next reported ratios ↓</a>
      </div>
      ${offline ? `<p class="sample-only">Try changing G5 in the reported file from 0.98 to 1. Select both files together. Which quarters still need review?</p>
      <p class="sample-only">Use invented data only. Keep the headers and Example Ridge identifiers.</p>
      <div id="stream-fields" hidden>
        <p><b>Files stay on this device.</b> Use invented or approved de-identified figures only.
          Keep names and confidential data out. The ZIP includes both original CSVs.</p>
        <div class="stream-rules">
          <p><b>Check the definitions first</b><br>Use the same material at mine and mill on a 100% project basis.
            Stop if your open-pit definitions differ.</p>
          <p>F1 = grade control ÷ depleted resource<br>
            F2 = mill feed ÷ (grade control + opening stock − closing stock)<br>F3 = F1 × F2</p>
        </div>
        <p>Enter the agreed codes independently of the files. Start with A–Z and use up to 24 uppercase letters, digits, underscores or hyphens.</p>
        <div class="gold-inputs">
          <label>Site code<input id="stream-site" placeholder="S-07" autocomplete="off" spellcheck="false"></label>
          <label>Stream code<input id="stream-id" placeholder="PIT-A" autocomplete="off" spellcheck="false"></label>
        </div>
      </div>
      <p>Set the expected window from your close calendar before choosing files. Both must cover exactly these 1–40 consecutive quarters.</p>
      <div class="gold-inputs">
        <label>First quarter<input id="pair-first" value="${sampleWindow.first}" placeholder="YYYYQ1" autocomplete="off" spellcheck="false"></label>
        <label>Last quarter<input id="pair-last" value="${sampleWindow.last}" placeholder="YYYYQ4" autocomplete="off" spellcheck="false"></label>
      </div>
      <p id="stream-hint" role="status" hidden></p>
      <div id="stream-templates" hidden>
        <p>Fill the empty measurements and ratios from separate records. Preserve the identifiers, headers and units.</p>
        <div class="actions">
          <a class="btn" id="stream-balance" download="stream-balance.csv">Blank balance CSV ↓</a>
          <a class="btn" id="stream-reported" download="stream-reported.csv">Blank reported ratios CSV ↓</a>
        </div>
      </div>
      <p>Use whole kg of contained gold and reported decimal ratios with up to six decimal places (1 = 100%). Each UTF-8 CSV must fit within 64 KiB.</p>
      <p id="pair-reference">Local CSVs are compared with the original sample. Keep a pair as the baseline to check the next opening against its prior close.</p>
      <label>Compare two local CSVs<input type="file" id="pair-files" multiple accept=".csv" autocomplete="off"></label>
      <p>To replay a review, set the expected quarters above and choose the original ZIP below.
      If you received its SHA-256 separately, paste it first to check that the files match.
      This check cannot establish who sent them.</p>
      <label class="gold-inputs">Expected ZIP SHA-256 (optional)<input id="pair-expected" autocomplete="off" spellcheck="false" placeholder="64 hexadecimal characters"></label>
      <label>Reopen a review ZIP<input type="file" id="pair-open" accept=".zip" autocomplete="off"></label>`
      : `<p>Only the built-in examples run here. To change other measurements, <a href="/mine-review.html" download="FrankenMining-review.html">save the offline review</a> and open it locally. Use invented data only.</p>`}
    </details>
  </div>
  <p role="status" id="pair-status" hidden></p>
  <small id="pair-conflict" hidden></small>
  <div id="paired" hidden>
    <div id="pair-revision" hidden>
      <strong id="pair-summary"></strong>
      <p id="pair-edits"></p>
    </div>
    <p id="pair-stock" class="note" hidden></p>
    <div class="actions screen" id="pair-controls">
      <label for="pair-period">Inspect a matched quarter</label>
      <select id="pair-period" autocomplete="off"></select>
      <button class="btn" type="button" id="pair-next" hidden>Next exception →</button>
      <button class="btn" type="button" id="pair-change" hidden>View changed quarter →</button>
    </div>
    <p id="pair-action" hidden></p>
    <div class="gold-findings" id="pair-result" aria-live="polite"></div>
    <p id="pair-source"></p>
    <div class="screen" id="pair-package">
      <a id="pair-zip" class="btn go" download="gold_review.zip">Download review ZIP</a>
      <p class="note" id="pair-contents"></p>
    </div>
    <small id="pair-zip-hash"></small>
    <a id="pair-download" class="screen" download="gold_matched.toml">Download matched worksheet</a>
    <code class="screen">fmine recon run --input gold_matched.toml --json</code>
    <div class="screen" id="stock-replay" hidden>
      <a download="gold_carry.toml" id="stock-download">Download with the preceding quarter</a>
      <code>fmine recon run --input gold_carry.toml --json</code>
    </div>
    <small id="pair-digests"></small>
    <small id="pair-prior" hidden></small>
    ${offline ? '<button class="btn screen" type="button" id="pair-pin" hidden>Keep these files as baseline</button>' : ""}
  </div>`;
}

function goldReview(offline: boolean) {
  const { text, rows, lines, sheetHash, registryHash, registry } = goldExample();
  const results = rows.map(assessGold);
  const comparisons = results.flatMap(r => r.factors);
  const initial = rows[0]!;
  const opening = rows.at(-1)!.closing_au_kg;
  const entry = (key: string, label: string, value: number | string) =>
    `<label>${label}<input type="text" inputmode="${key.startsWith("f") ? "decimal" : "numeric"}" id="gold-${key}" value="${value}" autocomplete="off"></label>`;
  return `<section class="review-page" id="gold">
    <p class="micro" id="gold-identity">Example Ridge · Synthetic gold reconciliation</p>
    <h2 class="screen sample-only">Would you sign off on <em class="g">100%?</em></h2>
    <h2 class="screen" id="stream-heading" hidden>Check a <em class="g">gold stream</em></h2>
    <h2 class="print">Quarterly gold reconciliation</h2>
    ${exportExercise(rows, offline)}
    <div id="gold-original">
    <p>Across the original eight quarters, <b>${comparisons.filter(f => f.matches).length} of ${comparisons.length}</b> reported ratios reproduce.
      <b>${results.filter(r => r.review).length} quarters</b> need review, including <b>${results.filter(r => r.masked).length}</b> where opposing deviations cancel out.</p>
    <div class="actions screen" data-interactive hidden>
      <label for="gold-period">Inspect a quarter</label>
      <select id="gold-period">${rows.map((q, i) => {
        const r = results[i]!;
        const cue = r.masked ? "Offset" : r.factors.some(f => !f.matches) ? "Mismatch" : r.review ? "Outside band" : "In band";
        return `<option value="${q.period}">${q.period} · ${cue}</option>`;
      }).join("")}<option value="2026Q1">2026Q1 · Your scenario</option></select>
      <button class="btn" id="gold-next" type="button">Try the next quarter →</button>
    </div>
    <div id="gold-trial" hidden>
      <p><b>2026Q1 · Hypothetical.</b> Opening stock carries forward from 2025Q4 at ${opening} kg. <span class="screen">Start with the first quarter’s other inputs. Change reported F2 to 1, then change mill feed to 1080 kg. Which discrepancy remains?</span></p>
      <fieldset class="screen" data-opening="${opening}">
        <legend>Use invented figures only. Enter reported ratios independently, with 1 meaning 100%.</legend>
        <div class="gold-inputs">
          ${entry("model", "Model (kg)", initial.resource_au_kg)}
          ${entry("call", "Grade control (kg)", initial.grade_control_au_kg)}
          ${entry("closing", "Closing stock (kg)", initial.closing_au_kg)}
          ${entry("mill", "Mill feed (kg)", initial.mill_feed_au_kg)}
          ${entry("f1", "Reported F1", initial.pack_f1_ratio)}
          ${entry("f2", "Reported F2", initial.pack_f2_ratio)}
          ${entry("f3", "Reported F3", initial.pack_f3_ratio)}
          <button type="button" id="gold-reset" class="btn">Reset inputs</button>
        </div>
      </fieldset>
    </div>
    <div class="gold-findings" id="gold-results" aria-live="polite">${rows.map((q, i) =>
      `<div data-period="${q.period}"${i ? " hidden" : ""}>${goldFinding(q, lines[i]!)}</div>`).join("")}
      <div id="gold-scenario" data-period="2026Q1" hidden></div></div>
    <div id="gold-export" hidden>
      <a id="gold-edited" class="screen" download="gold_scenario.toml">Download all nine quarters</a>
      <code class="screen">fmine recon run --input gold_scenario.toml --json</code>
      <small id="gold-digest"></small>
    </div>
    </div>
    <p class="note"><span id="gold-stream">North pit to mill A</span> · 100% project basis · kg of contained gold. Flag a ratio more than 5 percentage points from 100% or a reported difference above 0.01 percentage points. Checks use exact fractions before rounding. A difference alone cannot establish loss or cause.</p>
    <div class="actions screen" data-interactive hidden>
      <button class="btn" id="gold-print" type="button">Print review</button>
      <label><input type="checkbox" id="gold-only" autocomplete="off"> Print only the selected quarter</label>
    </div>
    <details class="screen" id="original-cli"><summary>Reproduce the comparison with the CLI</summary>
      <p>Use the open-pit gold definitions in registries/ffactors.toml at c6306c2b. Run from the repository root with the downloaded worksheet.</p>
      <a id="gold-download" href="data:text/plain;charset=utf-8,${encodeURIComponent(text)}" download="gold_pack.toml">Download the original eight quarters</a>
      <a id="gold-registry" href="data:text/plain;charset=utf-8,${encodeURIComponent(registry)}" download="ffactors.toml">Download the factor definitions</a>
      <code>fmine recon run --input gold_pack.toml --json</code>
      <p>Find the selected period in payload.quarters. Follow f2_claims.root to trace the mill and stock measurements.</p>
    </details>
    <small><span id="original-hash">Original gold_pack.toml · SHA-256 ${sheetHash}<br></span>ffactors.toml · SHA-256 ${registryHash}</small>
  </section>`;
}

export function studies(read = (file: string) => readFileSync(resolve(root, "tests/decisions", file))) {
  // FACT. These exact worksheets define the state order, units and signal meanings.
  // Do not silently apply the two-state calculation to a different policy.
  const cases = [
    { name: "Lumwana · Flotation", file: "lumwana_flotation.toml",
      sha: "6e2b2b92d9880740ef1239a7ade067da33de1848c8a035311821a04593c9966b",
      signals: ["High recovery signal", "Low recovery signal"],
      assumptions: "Assume 40% weight on 89.5% recovery and 60% on 92% recovery. The test identifies either state correctly 85% of the time. Ore hardness could change the payoffs.",
      source: "Public context only · Lumwana Site Visit, 25 Sep 2025, pp. 23, 28, 39" },
    { name: "Loulo · Plant expansion", file: "loulo_expansion.toml",
      sha: "d3ce1a6530d17181fc44a708791b70c1d96b81697e24c14d5a624604e2f4524b",
      signals: ["Costs revert", "High costs persist"],
      assumptions: "Give equal weight to processing costs of $19.63/t and $24.68/t. Assume the audit identifies either state correctly 80% of the time. Concession changes could alter the payoffs.",
      source: "Public context only · Loulo-Gounkoto Technical Report, 17 Mar 2023, pp. 36–37, 402, 405" },
  ];
  return cases.map(({ sha, ...details }): Study => {
    const bytes = read(details.file);
    if (createHash("sha256").update(bytes).digest("hex") !== sha)
      throw Error(`Recheck the study policy before using a revised ${details.file}.`);
    const text = bytes.toString("utf8");
    return { ...details, text, ...studyTerms(Bun.TOML.parse(text) as Parameters<typeof studyTerms>[0]) };
  });
}

// DESIGN (bd-m23m). Mirror the three challenges from tamper_exit_8/aisc.rs.
// Use the actual worksheet bytes for both the comparison and the download.
function ownershipReview() {
  const file = "attributed_march.toml";
  const text = readFileSync(resolve(root, "tests/costs", file), "utf8");
  const sha = createHash("sha256").update(text).digest("hex");
  if (sha !== "c75713c36fd7533dd9e26be66b4dbbcc46a02d21854c230bc0b265bf19f39bd1")
    throw Error("Recheck the March example against the revised West worksheet.");
  const input = Bun.TOML.parse(text) as { ownership_share: string; ounces_sold: string; cost: [{ usd: string }] };
  const [n, d] = input.ownership_share.split("/").map(Number);
  const share = 100 * n! / d!;
  const cents = Number(input.cost[0].usd.replace(".", ""));
  const sold = Number(input.ounces_sold);
  // East is the second synthetic book in fmine-verify/examples/aisc_review.rs.
  const east = { cents: 150001, sold: 200, share: 45 };
  const money = (c: number) => (c / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });
  const rate = (c: number, oz: number) => "$" + (c / (100 * oz)).toFixed(5).replace(/0+$/, "");
  const rows = [
    { label: "Revised interest", share: 60, cents, sold },
    { label: "Doubled amounts", share, cents: cents * 2, sold: sold * 2 },
    { label: "Original submission", share, cents, sold },
  ];
  const summary = rows.map((row, i) => {
    const issue = row.share !== share
      ? `West’s interest changed from ${share}% to ${row.share}%. Ask the controller to confirm the interest and its effective date. Keep both versions.`
      : row.cents !== cents || row.sold !== sold
        ? "Both cost and ounces doubled. Check for a repeated export before combining sites."
        : "";
    const total = row.cents + east.cents, ounces = row.sold + east.sold;
    return `<div data-submission="${i}"${i ? " hidden" : ""}>
      <div class="flow">
        <div>West · controller’s worksheet<b>${share}% · ${rate(cents, sold)}/oz</b>${money(cents)} over ${sold} oz sold</div>
        <div>West · ${row.label.toLowerCase()}<b>${row.share}% · ${rate(row.cents, row.sold)}/oz</b>${money(row.cents)} over ${row.sold} oz sold</div>
      </div>
      ${issue ? `<h3>Hold the subtotal</h3><p>${issue}</p>`
        : `<h3>Two sites · approximately ${rate(total, ounces)}/oz</h3>
          <p>West matches the worksheet. Add East’s ${money(east.cents)} over ${east.sold} oz sold at a ${east.share}% interest.
          Together that’s <b>${money(total)} over ${ounces} oz sold</b>. Both sites already applied their shares.
          Add the dollars and ounces once, then divide.</p>`}
    </div>`;
  }).join("");
  return `<section id="ownership" class="review-page" aria-labelledby="ownership-heading">
    <p class="micro">Synthetic close · March 2026 · USD accrual</p>
    <h2 id="ownership-heading">Same cost per ounce. <em class="g">Same stake?</em></h2>
    <p>West and East report all-in sustaining costs (AISC) for gold sold. Before combining the two sites,
      check West’s submission against the controller’s worksheet. Every version shows the same cost per ounce.</p>
    <div class="actions screen" data-interactive hidden>${rows.map((row, i) =>
      `<button class="btn" type="button" data-choice="${i}" aria-pressed="${i === 0}" aria-controls="ownership-result">${row.label}</button>`).join("")}</div>
    <div id="ownership-result" aria-live="polite" aria-atomic="true">${summary}</div>
    <p class="note">This exercise compares the displayed inputs. The command-line verifier also checks the underlying
      accounting records against separately trusted digests. Neither check establishes legal ownership or authorizes a posting.
      The two-site subtotal excludes corporate adjustments and eliminations.</p>
    <div class="actions screen">
      <a class="btn go" download="${file}" href="data:text/plain;charset=utf-8,${encodeURIComponent(text)}">Download West’s worksheet ↓</a>
      <button class="btn" id="ownership-print" type="button" data-interactive hidden>Print this comparison</button>
    </div>
    <code>fmine metrics cost --input ${file} --definition aisc@wgc-2018 --json</code>
    <code>Worksheet SHA-256 ${sha}</code>
  </section>`;
}

function studyReview() {
  const models = studies();
  const first = models[0]!;
  return `<section class="review-page" id="study">
    <p class="micro">Capital decision · Hypothetical scenarios</p>
    <h2>What is it worth to <em class="g">wait?</em></h2>
    <p class="screen">Compare the best immediate investment with a decision made after a study.
      Change the fee to see when the study stops paying for itself. The cost of waiting stays fixed.</p>
    <div class="screen" data-interactive hidden>
      <div class="study-controls">
        <label>Decision<select id="study-case" autocomplete="off">${models.map(m =>
          `<option data-model="${encodeURIComponent(JSON.stringify(m))}">${escape(m.name)}</option>`).join("")}</select></label>
        <label>Study fee · whole USD<input id="study-fee" value="${first.fee}" inputmode="numeric" autocomplete="off"></label>
      </div>
      <div class="actions">
        <button type="button" class="btn" id="study-reset">Original fee</button>
        <button type="button" class="btn" id="study-tie">Break-even fee</button>
        <button type="button" class="btn" id="study-above">$1 above break-even</button>
      </div>
    </div>
    <div id="study-result" aria-live="polite">${studyResult(first, quote(first, String(first.fee)))}</div>
    <div class="actions screen" data-interactive hidden>
      <a class="btn go" id="study-download">Download this decision ↓</a>
      <button type="button" class="btn" id="study-print">Print review</button>
      <label><input type="checkbox" id="study-only" autocomplete="off"> Print only this decision</label>
    </div>
    <code id="study-command">fmine decide card ${first.file} --brief</code>
    <code id="study-digest">Worksheet SHA-256 ${createHash("sha256").update(first.text).digest("hex")}</code>
    <p class="note">The choices, payoffs and probabilities are illustrative. No issuer affiliation, historical
      decision, realized savings or spending authority is implied.</p>
  </section>`;
}

function forecasts() {
  const { rows, digest } = frozen();
  return `<section id="forecast"><p class="micro">05 / Frozen 8 Dec 2026 · Outcomes pending</p><h2>What would count as a miss?</h2>
    <p>FrankenMining’s independent Q1 2027 gold production estimates use public data through Q3 2026. These are <b>uncalibrated</b>. The nominal 80% ranges have yet to earn that coverage. Each target uses the whole project in thousands of ounces (koz).</p>
    <table><thead><tr><th>Mine</th><th>Estimate</th><th>Low · P10</th><th>High · P90</th></tr></thead>
    <tbody>${rows.map((r) => `<tr><th scope="row">${escape(r.site)}</th><td>${r.point}</td><td>${r.lo}</td><td>${r.hi}</td></tr>`).join("")}</tbody></table>
    <div class="score screen" data-interactive hidden>
      <label>Mine<select id="site">${rows.map(({ site, lo, hi }) => `<option data-lo="${lo}" data-hi="${hi}">${escape(site)}</option>`).join("")}</select></label>
      <label>Hypothetical outcome (koz)<input id="outcome" inputmode="decimal" autocomplete="off" placeholder="Try 200"></label>
      <output id="score" aria-live="polite">Enter a value to try a score.</output>
    </div>
    <p class="print" id="print-score" hidden></p>
    <p>Lower scores are better. Start with the width of the range and add ten times the distance outside it. A wide interval costs points even on a hit. Trying an outcome leaves the record unchanged.</p>
    <p class="note">Only Barrick’s first Q1 2027 Mine Stats release can resolve these targets. Compare all three with a simple run-rate forecast and any eligible quarterly guidance on the same sites. Keep missing results open.</p>
    <div class="citation"><a href="${source}/${record}/forecasts.csv">Forecast rows</a> · <a href="${source}/${record}/manifest.toml">Manifest</a> · <a href="${source}/${record}/rules.toml">Scoring rules</a> · <a href="${source}/${record}/rules.tsr">Rules timestamp</a> · <a href="${source}/${record}/record.tsr">Forecast timestamp</a> · <a href="/#journal">Explore the journal</a><code>Record SHA-256 ${digest}</code></div>
  </section>`;
}

function pilot() {
  return `<section id="pilot"><p class="micro">06 / Proposed evaluation · No site results yet</p><h2>Start with a public review.</h2>
    <p>Give a site metallurgist and a controller twenty minutes with either case. Which question would their current close already answer? What evidence would they need before changing a forecast? The first discussion needs no mine files.</p>
    <ol>
      <li><b>Agree on one decision.</b> Choose one wholly owned site with a documented variance. Set materiality, acceptable false alarms and review hours before seeing any results. Keep the existing close as the comparison.</li>
      <li><b>Replay 8–12 quarters only with approval.</b> Work on site from read-only exports of dispatch, survey, assays, plant and inventory. Rebuild each month using only records then available. Withhold the later investigation. Have the site’s qualified person, metallurgist and controller judge anonymized findings blind.</li>
      <li><b>Run alongside the team for two future quarters.</b> Freeze both forecasts before results. Compare misses, time to a material finding, false alarms and staff hours. Stop if nothing material surfaces earlier, the burden exceeds the agreed limit or the evidence cannot be reconstructed.</li>
    </ol>
    <p class="note">The intended role is independent review. Site staff retain sign-off, the ERP retains the accounts and control systems stay isolated. No personnel monitoring. Financial benefit and forecast improvement remain unproven.</p>
    <div class="actions screen"><a class="btn go" href="/#capital">Explore capital decisions →</a><a class="btn" href="/#stack">See the proposed connections</a></div>
  </section>`;
}

export function review(offline = false) {
  const license = readFileSync(resolve(import.meta.dir, "../node_modules/fflate/LICENSE"), "utf8");
  return `<article class="review wrap"${offline ? "" : " data-pagefind-body"}>
    <header class="opening"><p class="micro">FrankenMining / Mine reconciliation</p>
    <h1>What do <em class="g">ounces leave out?</em></h1>
    <p class="lede">At Kibali and Pueblo Viejo, the gold totals below differ by less than 2% from their respective estimates. FrankenMining helps teams trace the larger differences in tonnes and grade before relying on the next forecast.</p>
    <div class="actions screen"><a class="btn go" href="#north-mara">Trace North Mara’s cost increase ↓</a><a href="#study">Price a study before investing ↓</a><a href="#gold">Synthetic case · Find the 180 kg gap ↓</a><a href="#shift">Try the disputed close</a><button class="btn" id="print" data-interactive hidden>Print or save PDF</button>${offline ? '<a href="#gold-import">Compare two spreadsheets</a><a id="stream-entry" href="#gold" data-interactive hidden>Check a coded stream ↓</a>' : '<a class="btn" href="/mine-review.html" download="FrankenMining-review.html">Save offline copy</a>'}<a href="#pilot">Evaluate at a site</a></div>
    <a class="next screen" href="#ownership">Check West’s ownership before combining two sites ↓</a>
    <p class="note">Independent analysis of public reports. No issuer affiliation or endorsement. No confidential data required.</p></header>
    ${publicCases()}
    ${costReview(offline)}
    ${costEvidence()}
    ${ownershipReview()}
    <div class="review-page">${partnerCheck()}${exercise()}</div>
    ${goldReview(offline)}
    ${studyReview()}
    <div class="review-page">${forecasts()}${pilot()}</div>
    <details class="screen" data-pagefind-ignore><summary>Workbook reader · fflate license</summary><small>${escape(license)}</small></details>
  </article>`;
}
