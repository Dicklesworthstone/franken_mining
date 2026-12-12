//! DESIGN (bd-gss5). Recovery uses exact fraction strings and mixed PDF/workbook support.
//! Check each reported leaf against its owning Claim. Registered-file audits also replay the model.

use super::{BTreeMap, BTreeSet, ExactQty, Json, Locator, canonical_u64_num, valid_digest};
use crate::mine_ledger::rat_text;

type Support = BTreeMap<String, String>;

fn text<'a>(obj: &'a Json, key: &str) -> Option<&'a str> {
    obj.get(key)?.as_str().filter(|s| !s.is_empty())
}

fn rational(value: &Json) -> Option<ExactQty> {
    let s = value.as_str()?;
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let r = ExactQty::new(n.parse().ok()?, d.parse().ok()?).ok()?;
    (rat_text(r) == s).then_some(r)
}

fn anchors(claim: &Json, allowed: &Support, expected: usize) -> Option<Support> {
    let mut out = Support::new();
    let mut seen = BTreeSet::new();
    for a in claim.get("anchors")?.as_array()? {
        let file = text(a, "file")?;
        let locator = text(a, "locator")?;
        let digest = text(a, "sha256")?;
        // PDF names are escaped. Workbook anchors retain their corpus directory, while
        // the source Claims and count inputs use the workbook basename.
        let pdf = Locator::format_citation(file, locator);
        let (key, at) = if allowed.contains_key(&pdf) {
            (pdf.clone(), pdf)
        } else {
            if file.split('/').any(|part| matches!(part, "" | "." | "..")) {
                return None;
            }
            (
                format!("{}:{locator}", file.rsplit('/').next()?),
                format!("{file}:{locator}"),
            )
        };
        if allowed.get(&key)? != digest
            || !seen.insert(key)
            || out.insert(at, digest.to_owned()).is_some()
        {
            return None;
        }
    }
    (out.len() == expected).then_some(out)
}

#[derive(Default)]
struct Checked(BTreeSet<String>);

impl Checked {
    fn leaf<'a>(
        &mut self,
        obj: &'a Json,
        path: String,
        name: &str,
        support: &Support,
    ) -> Option<&'a Json> {
        if obj.as_object()?.len() != 4
            || text(obj, "rule")?.strip_prefix("recovery.")? != name
            || text(obj, "rules_version")? != fmine_metrics::recovery::RULES_VERSION
            || support.is_empty()
            || !obj
                .get("in")?
                .as_array()?
                .iter()
                .map(Json::as_str)
                .eq(support.keys().map(|k| Some(k.as_str())))
        {
            return None;
        }
        self.0.insert(path);
        obj.get("v")
    }

    fn estimate(
        &mut self,
        claim: &Json,
        path: &str,
        field: &str,
        rule: &str,
        support: &Support,
    ) -> Option<()> {
        let range = claim.get(field)?;
        if range.get("closed")?.as_bool() != Some(true) {
            return None;
        }
        let mut number = |key| {
            rational(self.leaf(
                range.get(key)?,
                format!("{path}.{field}.{key}"),
                rule,
                support,
            )?)
        };
        let point = number("point")?;
        let lo = number("lo")?;
        let hi = number("hi")?;
        (lo.checked_cmp(point).ok()?.is_le() && point.checked_cmp(hi).ok()?.is_le()).then_some(())
    }
}

pub(super) fn checked_values(
    section: &Json,
    path: &str,
    sources: &BTreeMap<&str, &str>,
) -> Option<BTreeSet<String>> {
    if text(section, "schema")? != "fmine.recovery.gap.v1"
        || text(section, "rules_version")? != crate::recovery::RULES_VERSION
        || section.get("descriptive_only")?.as_bool() != Some(true)
        || section.get("identifying")?.as_bool() != Some(false)
    {
        return None;
    }
    let mut checked = Checked::default();
    let mut documents = BTreeMap::new();
    for doc in section.get("documents")?.as_array()? {
        let key = Locator::format_citation(text(doc, "file")?, "");
        if documents.insert(key, text(doc, "sha256")?).is_some() {
            return None;
        }
    }
    let mut pdf = Support::new();
    let ownership = section.get("ownership_source")?;
    for row in section
        .get("training_inputs")?
        .as_array()?
        .iter()
        .chain([ownership])
    {
        let at = text(row, "at")?;
        let digest = text(row, "sha256")?;
        let readers = row.get("readers")?.as_array()?;
        let (file, address) = at.split_once(":p")?;
        let (page, table) = address.split_once(':')?;
        let (table, cell) = table.split_once(':')?;
        let (label, column) = cell.split_once('/')?;
        let number = page.parse::<u64>().ok()?;
        if number == 0
            || number.to_string() != page
            || table.is_empty()
            || label.is_empty()
            || column.is_empty()
            || !valid_digest(digest)
            || readers.len() < 2
            || readers.iter().any(|r| r.as_str().is_none_or(str::is_empty))
            || !readers.windows(2).all(|r| r[0].as_str() < r[1].as_str())
            || documents.get(&format!("{file}:"))? != &digest
            || pdf.insert(at.to_owned(), digest.to_owned()).is_some()
        {
            return None;
        }
    }
    let owner = section.get("ownership_claim")?;
    let own = anchors(owner, &pdf, 1)?;
    if !own.contains_key(text(ownership, "at")?) || pdf.len() != 21 {
        return None;
    }
    let interest = rational(checked.leaf(
        owner.get("value")?,
        format!("{path}.ownership_claim.value"),
        "ownership_interpretation",
        &own,
    )?)?;
    let training = section.get("training_claims")?.as_array()?;
    if interest != ExactQty::from_integer(100) || training.len() != 20 {
        return None;
    }
    for (i, claim) in training.iter().enumerate() {
        let inputs = anchors(claim, &pdf, 2)?;
        let reading = &section.get("training_inputs")?.as_array()?[i];
        if !inputs.contains_key(text(ownership, "at")?)
            || !inputs.contains_key(text(reading, "at")?)
        {
            return None;
        }
        checked.estimate(
            claim,
            &format!("{path}.training_claims[{i}]"),
            "value",
            "printed_quantity",
            &inputs,
        )?;
    }
    let fit = section.get("fit")?;
    let inputs = anchors(fit, &pdf, pdf.len())?;
    let fit_path = format!("{path}.fit");
    for (field, rule) in [
        ("mean_head_percent", "mean_head"),
        ("constant_tails_percent", "constant_tails"),
        ("intercept_percent", "ols_intercept"),
        ("slope", "ols_slope"),
    ] {
        checked.estimate(fit, &fit_path, field, rule, &inputs)?;
    }
    for (name, divisor, n) in [
        ("residual_sample", "sample", 9),
        ("regression_error", "regression", 8),
    ] {
        let key = format!("{name}_divisor");
        if checked
            .leaf(
                fit.get(&key)?,
                format!("{fit_path}.{key}"),
                &format!("{divisor}_divisor"),
                &inputs,
            )?
            .u64()?
            != n
        {
            return None;
        }
        let key = format!("{name}_variance_at_printed");
        rational(checked.leaf(
            fit.get(&key)?,
            format!("{fit_path}.{key}"),
            &format!("{name}_variance"),
            &inputs,
        )?)?;
        let key = format!("{name}_sd_at_printed");
        for part in ["approx", "lo", "hi"] {
            checked
                .leaf(
                    fit.get(&key)?.get(part)?,
                    format!("{fit_path}.{key}.{part}"),
                    &format!("{name}_sd"),
                    &inputs,
                )?
                .f64()?;
        }
    }
    let mut all_cells = Support::new();
    let quarters = section.get("quarters")?.as_array()?;
    let mut computed = 0;
    for (i, q) in quarters.iter().enumerate() {
        let mut allowed = pdf.clone();
        for cell in q.get("source_claims")?.as_array()? {
            let at = text(cell, "at")?;
            let digest = text(cell, "sha256")?;
            let (file, _, cell_ref) = super::split_workbook_locator(at)?;
            if sources.get(file)? != &digest
                || super::parse_a1_ref(cell_ref).is_none()
                || text(cell, "period")? != text(q, "quarter")?
                || text(cell, "vintage")? != text(q, "first_registered_release")?
            {
                return None;
            }
            allowed.insert(at.to_owned(), digest.to_owned());
            all_cells.insert(at.to_owned(), digest.to_owned());
        }
        let base = format!("{path}.quarters[{i}]");
        let operating = q.get("operating_claims")?.as_array()?;
        for (j, claim) in operating.iter().enumerate() {
            let inputs = anchors(claim, &allowed, 2)?;
            if !inputs.contains_key(text(ownership, "at")?)
                || inputs.keys().all(|key| pdf.contains_key(key))
            {
                return None;
            }
            checked.estimate(
                claim,
                &format!("{base}.operating_claims[{j}]"),
                "value",
                "printed_quantity",
                &inputs,
            )?;
        }
        if text(q, "status")? == "refused" {
            q.get("refusal")?;
            continue;
        }
        if text(q, "status")? != "ok" || operating.len() != 4 || allowed.len() != pdf.len() + 4 {
            return None;
        }
        computed += 1;
        for model in ["constant_tails", "grade_dependent_tails"] {
            let claim = q.get(model)?;
            let inputs = anchors(claim, &allowed, allowed.len())?;
            for (field, rule) in [
                ("expected_recovery_percent", "expected_recovery"),
                ("gap_pp", "gap_pp"),
                ("copper_difference_kt", "copper_difference"),
                ("fraction_of_reported_output", "fraction_of_reported_output"),
            ] {
                checked.estimate(claim, &format!("{base}.{model}"), field, rule, &inputs)?;
            }
        }
    }
    for (key, n) in [
        ("quarters", quarters.len()),
        ("computed", computed),
        ("refused", quarters.len() - computed),
    ] {
        let obj = section.get("counts")?.get(key)?;
        let value = checked.leaf(obj, format!("{path}.counts.{key}"), "count", &all_cells)?;
        if canonical_u64_num(value)? != n as u64 {
            return None;
        }
    }
    Some(checked.0)
}
