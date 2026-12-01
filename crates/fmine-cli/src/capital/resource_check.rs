//! Thin CLI adapter for `fmine.resource-check.v1` target worksheets (`BD-350.S3`).
//! Determinism: Exact
use crate::Envelope;
use fmine_core::anchor::SourceAnchor;
use fmine_econ::resource::{RESOURCE_WORKSHEET_SCHEMA, evaluate_resource_worksheet_toml};
use fmine_evidence::Refusal;

pub(crate) const VERB: &str = "check resource";
pub(crate) const SCHEMA: &str = RESOURCE_WORKSHEET_SCHEMA;

pub(crate) fn evaluate_text(
    text: &str,
    src_json: &str,
    src: &SourceAnchor,
) -> Result<Envelope, Refusal> {
    let sha = fmine_core::Digest32(src.artifact_sha256).to_hex();
    let ev = evaluate_resource_worksheet_toml(text, src_json, &sha).map_err(|e| e.to_refusal())?;
    let mut env = Envelope::ok(VERB, ev.payload_json, Vec::new());
    env.rendered_markdown = Some(ev.rendered_markdown);
    env.no_claim = Some(ev.no_claim);
    Ok(env)
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_screen_target_dispatches_resource_check_end_to_end() {
        struct Guard(std::path::PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("fmine-rc-e2e-{}", std::process::id()));
        let _g = Guard(dir.clone());
        std::fs::create_dir_all(&dir).expect("mkdir");
        let ok = "schema = \"fmine.resource-check.v1\"\ndocument = \"E182\"\nevidence = \"synthetic\"\nprospect_metal = \"gold_usd_per_oz\"\nprospect_price = \"1200\"\nprospect_year = \"2021\"\n[[row]]\ncategory = \"ind\"\ntonnes = \"10.0\"\ntonnes_step = \"0.1\"\ntonnes_unit = \"Mt\"\ntonnes_locator = \"e:t\"\ngrade = \"3.11\"\ngrade_step = \"0.01\"\ngrade_unit = \"g/t\"\ngrade_locator = \"e:g\"\nmetal = \"1.00\"\nmetal_step = \"0.01\"\nmetal_unit = \"Moz\"\nmetal_locator = \"e:oz\"\n[[cutoff]]\ncost_usd_per_t = \"243.89\"\ngold_usd_per_oz = \"1700\"\nroyalty_fraction = \"0.0102\"\nrefining_usd_per_oz = \"0.38\"\nrecovery_kind = \"affine_reciprocal_pct\"\nparam_a = \"100.79\"\nparam_b = \"120.0447\"\nbracket_lo_gpt = \"2.0\"\nbracket_hi_gpt = \"30.0\"\n";
        std::fs::write(dir.join("01_e182.toml"), ok).expect("write");
        let env = crate::screen_target::execute(&dir, &dir, None);
        assert!(env.refusal.is_none());
        assert!(env.payload_json.contains("\"screened\":1"));
        assert!(env.payload_json.contains("5.664947"));
        assert!(env.payload_json.contains("BARRICK-RESERVE-2021"));
    }
}
