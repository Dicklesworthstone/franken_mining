//! DESIGN (bd-m23m). Reconcile a separately pinned controller statement to
//! retained site evidence. No allocation, balancing entry or posting authority.
//! Determinism: Exact

use super::{
    BTreeMap, BTreeSet, Metric, Output, Path, Site, VerifyError, check_expected, group, identifier,
    invalid, limited_reader, parse_digest32_hex, rate, sha256,
};
use VerifyError::Incompatible;
use std::fmt::Write as _;

type Result<T> = std::result::Result<T, VerifyError>;
const OVERFLOW: VerifyError = Incompatible("group close outside exact arithmetic range");
pub(super) const CORPORATE: &str = "corporate_general_and_administrative";

fn amount(raw: &str) -> Result<i128> {
    raw.parse::<i128>()
        .ok()
        .filter(|n| n.to_string() == raw)
        .ok_or(Incompatible(
            "expected canonical integer cents or sold units",
        ))
}

fn member<'a>(sites: &'a [Site], name: &str) -> Result<&'a Site> {
    sites
        .iter()
        .find(|s| s.name == name)
        .ok_or(Incompatible("statement names an unknown site"))
}

pub(super) fn verify(args: &[String], metric: &Metric, context: &mut String) -> Result<String> {
    let [path, pin, pairs @ ..] = args else {
        return Err(VerifyError::Usage(
            "expected --close STATEMENT SHA256 DIR PIN DIR PIN ...".into(),
        ));
    };
    let expected = parse_digest32_hex(pin)?;
    let bytes = limited_reader(Path::new(""), 64 * 1024)(path)?;
    if sha256(&bytes) != expected {
        return Err(invalid("controller statement digest differs"));
    }
    let _ = write!(context, r#""statement_sha256":"{expected}","#);
    let mut lines = std::str::from_utf8(&bytes)
        .map_err(|_| Incompatible("expected a UTF-8 close statement"))?
        .lines();
    let unit = metric.unit;
    let header = format!("fmine.cost-close.v1\t{}\t{unit}", metric.definition);
    if lines.next() != Some(header.as_str()) {
        return Err(Incompatible(
            "statement version, definition or sold unit differs",
        ));
    }

    let group = group(pairs, metric, Output::Close)?;
    let sites = &group.sites;
    let mut members = BTreeSet::new();
    let mut references = BTreeSet::new();
    let mut reported = None;
    let mut adjustments = Vec::new();
    let mut corporate = 0_i128;
    let mut eliminated = 0_i128;
    let mut internal_sales = 0_i128;
    let mut purchases = BTreeMap::new();
    let mut sales = BTreeMap::new();
    for (index, line) in lines.enumerate() {
        let source_line = index + 2;
        let fields: Vec<_> = line.split('\t').collect();
        let [kind, id, rest @ ..] = fields.as_slice() else {
            return Err(Incompatible("missing close row fields"));
        };
        if *kind == "site" {
            let [book, worksheet] = rest else {
                return Err(Incompatible(
                    "expected site name, book and worksheet expectation",
                ));
            };
            let site = member(sites, id)?;
            if site.book != *book || !members.insert(*id) {
                return Err(Incompatible("repeated site or different local book"));
            }
            if let Err(error) = check_expected(site, worksheet, metric) {
                let _ = write!(context, r#""site":"{id}","statement_line":{source_line},"#);
                return Err(error);
            }
            continue;
        }
        if id.len() > 128 || !identifier(id) || !references.insert(*id) {
            return Err(Incompatible("invalid or repeated close source reference"));
        }
        match (*kind, rest) {
            ("reported", [cents, sold]) => {
                let sold = amount(sold)?;
                if reported.is_some() || sold <= 0 {
                    return Err(Incompatible(
                        "one reported total with positive sales is required",
                    ));
                }
                reported = Some((*id, amount(cents)?, sold));
            }
            ("corporate", [account, cents]) => {
                let cents = amount(cents)?;
                // registries/metrics.toml excludes G&A from gold TCC and copper C1.
                if *account != CORPORATE
                    || !matches!(
                        metric.definition,
                        "aisc@wgc-2018"
                            | "aic@wgc-2018"
                            | "aisc.gold@barrick-q2-2026"
                            | "aisc.copper@barrick-q2-2026"
                    )
                    || cents <= 0
                {
                    return Err(Incompatible(
                        "expected positive corporate G&A under an eligible definition",
                    ));
                }
                if sites.iter().any(|s| s.includes_corporate) {
                    return Err(Incompatible(
                        "site already includes corporate G&A, overlap cannot be ruled out",
                    ));
                }
                corporate = corporate.checked_add(cents).ok_or(OVERFLOW)?;
                adjustments.push(format!(
                    r#"{{"kind":"corporate","reference":"{id}","line":{source_line},"account":"{account}","usd_cents":"{cents}"}}"#
                ));
            }
            ("eliminate", [seller, buyer, account, cents, sold]) => {
                let cents = amount(cents)?;
                let sold = amount(sold)?;
                if seller == buyer || cents <= 0 || sold < 0 {
                    return Err(Incompatible(
                        "expected distinct counterparties, positive cost and nonnegative internal sales",
                    ));
                }
                let supply = member(sites, seller)?;
                let cost = member(sites, buyer)?
                    .included_debits
                    .get(*account)
                    .ok_or(Incompatible("buyer account is not an included debit cost"))?;
                // Separate invoices may draw on the same account or sales volume.
                // Bound the cumulative removals before any group rate is shown.
                let used = purchases.entry((*buyer, *account)).or_insert(0_i128);
                *used = used.checked_add(cents).ok_or(OVERFLOW)?;
                let shipped = sales.entry(*seller).or_insert(0_i128);
                *shipped = shipped.checked_add(sold).ok_or(OVERFLOW)?;
                if *used > *cost || *shipped > supply.quantity {
                    return Err(Incompatible(
                        "eliminations exceed buyer account or seller volume",
                    ));
                }
                eliminated = eliminated.checked_add(cents).ok_or(OVERFLOW)?;
                internal_sales = internal_sales.checked_add(sold).ok_or(OVERFLOW)?;
                adjustments.push(format!(
                    r#"{{"kind":"eliminate","reference":"{id}","line":{source_line},"seller":"{seller}","buyer":"{buyer}","account":"{account}","usd_cents":"-{cents}","internal_{unit}":"{sold}"}}"#
                ));
            }
            _ => return Err(Incompatible("unknown close row or wrong field count")),
        }
    }
    if members.len() != sites.len() {
        return Err(Incompatible("a supplied site lacks a controller worksheet"));
    }
    let (reference, total, sold) = reported.ok_or(Incompatible("missing reported close"))?;
    let cents = group
        .cents
        .checked_add(corporate)
        .and_then(|v| v.checked_sub(eliminated))
        .ok_or(OVERFLOW)?;
    let quantity = group.quantity.checked_sub(internal_sales).ok_or(OVERFLOW)?;
    let residual = total.checked_sub(cents).ok_or(OVERFLOW)?;
    let volume = sold.checked_sub(quantity).ok_or(OVERFLOW)?;
    let scope = &sites[0].scope;
    let _ = write!(
        context,
        r#""issuer":"{}","month":"{}","basis":"{}","definition":"{}","definition_tag":"{}","site_count":{},"site_usd_cents":"{}","site_{unit}":"{}","adjustments":[{}],"corporate_usd_cents":"{corporate}","eliminated_usd_cents":"{eliminated}","internal_{unit}":"{internal_sales}","reported_reference":"{reference}","reported_usd_cents":"{total}","reported_{unit}":"{sold}","computed_usd_cents":"{cents}","computed_{unit}":"{quantity}","residual_usd_cents":"{residual}","residual_{unit}":"{volume}","no_claim":"Reported minus computed on supplied sites. Controller-declared adjustments. No authentication of invoices, completeness, posting or approval.","#,
        scope.issuer,
        scope.month,
        scope.basis,
        metric.definition,
        scope.tag,
        sites.len(),
        group.cents,
        group.quantity,
        adjustments.join(",")
    );
    let rows = sites
        .iter()
        .map(|site| site.summary.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let _ = write!(context, r#""sites":[{rows}],"#);
    if quantity <= 0 || residual != 0 || volume != 0 {
        return Err(Incompatible(
            "reported close differs from supported cost or sales",
        ));
    }
    let ratio = rate(cents, quantity).map_err(|e| Incompatible(e.0))?;
    Ok(format!(
        r#""numerator_usd_cents":"{cents}","sold_{unit}":"{quantity}","usd_per_{unit}_sold":"{ratio}""#
    ))
}
