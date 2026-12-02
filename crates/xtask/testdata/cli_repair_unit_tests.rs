#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
    use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH};
    use fmine_ledger::segment::SegmentWriter;
    use fmine_runtime::{ClockError, WallClock};

    struct FixedClock(i64);
    impl WallClock for FixedClock {
        fn now_ns(&self) -> Result<i64, ClockError> {
            Ok(self.0)
        }
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("fmine-cli-repair-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    #[test]
    fn test_po_adit_3_repair_plan_and_apply_on_torn_segment_and_journal() {
        let dir = scratch_dir("both");
        let root = workspace_root();

        // 1) FMT-SEG-1 torn segment end-to-end through CLI repair plan / apply / doctor.
        let seg_path = dir.join("site.fmseg");
        let mut writer = SegmentWriter::create(
            &seg_path,
            "CELL-SITE(lumwana)",
            0,
            GENESIS_PREV_HASH,
            Vec::new(),
        )
        .expect("create segment");
        let anchor = LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "CELL-SITE(lumwana)".to_string(),
            ledger_epoch: 1,
            commit_sequence: 0,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(b"s0"),
        };
        let b0 = DeltaBatch {
            format_version: FMT_LEDGER_V1,
            cell_id: "CELL-SITE(lumwana)".to_string(),
            epoch: 1,
            seq: 0,
            prev_hash: GENESIS_PREV_HASH,
            anchor,
            deltas: vec![DeltaOp::new("k0", DeltaKind::Put, b"v0".to_vec())],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        writer.append(&b0).expect("append b0");
        drop(writer);

        {
            let mut f = OpenOptions::new()
                .append(true)
                .open(&seg_path)
                .expect("open");
            f.write_all(&[99, 0, 0, 0, b'F', b'M', b'N']).expect("tear");
            f.sync_all().expect("sync");
        }

        let plan_cmd = parse(&[
            "repair".into(),
            "plan".into(),
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
        ])
        .expect("parse plan");
        let plan_env = execute(&plan_cmd, &root);
        assert_eq!(plan_env.exit_code, 0);
        assert!(
            plan_env
                .payload_json
                .contains("\"action\":\"truncate_torn_tail\"")
        );
        let digest = extract_json_field(&plan_env.payload_json, "plan_digest");
        assert_eq!(digest.len(), 64);

        // Wrong digest MUST refuse with FMINE-REF-505 (exit 8) and leave file torn.
        let bad_apply = parse(&[
            "repair".into(),
            "apply".into(),
            "0".repeat(64),
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
        ])
        .expect("parse bad apply");
        let bad_env = execute(&bad_apply, &root);
        assert_eq!(bad_env.exit_code, 8);
        assert_eq!(
            bad_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-505")
        );

        // Exact digest repairs cleanly and doctor then reports ok:true.
        let ok_apply = parse(&[
            "repair".into(),
            "apply".into(),
            digest,
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
        ])
        .expect("parse apply");
        let ok_env = execute(&ok_apply, &root);
        assert_eq!(ok_env.exit_code, 0);
        assert!(ok_env.payload_json.contains("\"retained_records\":1"));

        let doc_cmd = crate::doctor::parse(&[
            "doctor".into(),
            "--segment".into(),
            seg_path.to_string_lossy().into_owned(),
        ])
        .expect("parse doctor");
        let doc_env = crate::doctor::execute(&doc_cmd, &root);
        assert_eq!(doc_env.exit_code, 0);
        assert!(doc_env.payload_json.contains("\"ok\":true"));

        // 2) FJR1 forecast journal torn tail end-to-end.
        let j_path = dir.join("forecast.fjr");
        let mut j = fmine_io::forecast::Journal::create(
            &j_path,
            "CELL-PUBLIC(barrick)",
            1_000_000,
            &FixedClock(1_700_000_000_000_000_000),
        )
        .expect("create journal");
        j.append(
            "op-1",
            &FixedClock(1_700_000_001_000_000_000),
            |_, _| Ok(()),
        )
        .expect("append");
        drop(j);

        {
            let mut f = OpenOptions::new().append(true).open(&j_path).expect("open");
            f.write_all(b"464d4e45deadbeef").expect("tear line");
            f.sync_all().expect("sync");
        }
        let j_plan_cmd = parse(&[
            "repair".into(),
            "plan".into(),
            "--journal".into(),
            j_path.to_string_lossy().into_owned(),
        ])
        .expect("parse j plan");
        let j_plan_env = execute(&j_plan_cmd, &root);
        assert_eq!(j_plan_env.exit_code, 0);
        assert!(
            j_plan_env
                .payload_json
                .contains("\"target_kind\":\"forecast_journal\"")
        );
        let j_digest = extract_json_field(&j_plan_env.payload_json, "plan_digest");

        let j_apply_cmd = parse(&[
            "repair".into(),
            "apply".into(),
            j_digest,
            "--journal".into(),
            j_path.to_string_lossy().into_owned(),
        ])
        .expect("parse j apply");
        let j_apply_env = execute(&j_apply_cmd, &root);
        assert_eq!(j_apply_env.exit_code, 0);
        assert!(j_apply_env.payload_json.contains("\"retained_records\":2"));
        assert!(fmine_io::forecast::Journal::open_read(&j_path, None).is_ok());

        // A foreign file at the next repair's evidence path is refused with the code a segment repair
        // gives (FMINE-REF-505), and the torn journal is left as it is.
        {
            let mut f = OpenOptions::new().append(true).open(&j_path).expect("open");
            f.write_all(b"464d4e45deadbeef").expect("tear line again");
            f.sync_all().expect("sync");
        }
        let torn_again = std::fs::read(&j_path).expect("read torn journal");
        let j_plan2_env = execute(&j_plan_cmd, &root);
        assert_eq!(j_plan2_env.exit_code, 0);
        let j_evidence = extract_json_field(&j_plan2_env.payload_json, "evidence_path");
        std::fs::write(&j_evidence, b"not this repair's bytes").expect("foreign evidence file");
        let j_apply2_cmd = parse(&[
            "repair".into(),
            "apply".into(),
            extract_json_field(&j_plan2_env.payload_json, "plan_digest"),
            "--journal".into(),
            j_path.to_string_lossy().into_owned(),
        ])
        .expect("parse j apply 2");
        let j_apply2_env = execute(&j_apply2_cmd, &root);
        assert_eq!(j_apply2_env.exit_code, 8);
        assert_eq!(
            j_apply2_env.refusal.as_ref().map(|r| r.code),
            Some("FMINE-REF-505")
        );
        assert_eq!(std::fs::read(&j_path).expect("journal kept"), torn_again);
        assert_eq!(
            std::fs::read(&j_evidence).expect("foreign file kept"),
            b"not this repair's bytes"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A terminated final journal line whose frame CRC verifies was written whole, so `repair plan` refuses
    /// it (`FMINE-REF-505`) instead of truncating it as torn, whether it breaks the chain (a duplicated
    /// record) or this build cannot decode it (a newer record version). The journal is left as it was.
    #[test]
    fn test_f7_journal_repair_refuses_a_whole_final_line_it_cannot_verify() {
        let dir = scratch_dir("whole-line");
        let root = workspace_root();
        let j_path = dir.join("forecast.fjr");
        let mut j = fmine_io::forecast::Journal::create(
            &j_path,
            "CELL-PUBLIC(barrick)",
            1_000_000,
            &FixedClock(1_700_000_000_000_000_000),
        )
        .expect("create journal");
        j.append(
            "op-1",
            &FixedClock(1_700_000_001_000_000_000),
            |_, _| Ok(()),
        )
        .expect("append");
        drop(j);
        let clean = std::fs::read(&j_path).expect("read journal");
        let last_line = clean[..clean.len() - 1]
            .rsplit(|&b| b == b'\n')
            .next()
            .expect("last line")
            .to_vec();

        let hex_frame = |line: &[u8]| -> Vec<u8> {
            line.as_chunks::<2>()
                .0
                .iter()
                .map(|p| u8::from_str_radix(std::str::from_utf8(p).expect("hex"), 16).expect("hex"))
                .collect()
        };
        let mut newer = hex_frame(&last_line);
        newer[8..10].copy_from_slice(&2_u16.to_le_bytes());
        let body_end = newer.len() - 4;
        let crc = crc32c(&newer[..body_end]);
        newer[body_end..].copy_from_slice(&crc.to_le_bytes());
        let newer_line: String = newer.iter().map(|b| format!("{b:02x}")).collect();

        let plan_cmd = parse(&[
            "repair".into(),
            "plan".into(),
            "--journal".into(),
            j_path.to_string_lossy().into_owned(),
        ])
        .expect("parse plan");
        for (label, final_line) in [
            ("duplicated", last_line),
            ("newer", newer_line.into_bytes()),
        ] {
            let mut damaged = clean.clone();
            damaged.extend_from_slice(&final_line);
            damaged.push(b'\n');
            std::fs::write(&j_path, &damaged).expect("write journal");
            let env = execute(&plan_cmd, &root);
            assert_eq!(env.exit_code, 8, "{label}: {}", env.payload_json);
            assert_eq!(
                env.refusal.as_ref().map(|r| r.code),
                Some("FMINE-REF-505"),
                "{label}"
            );
            assert_eq!(
                std::fs::read(&j_path).expect("journal kept"),
                damaged,
                "{label}"
            );
        }

        // A terminated final line that is not a whole frame is still torn, and still repaired.
        let mut torn = clean.clone();
        torn.extend_from_slice(b"464d4e45deadbeef\n");
        std::fs::write(&j_path, &torn).expect("write torn journal");
        let env = execute(&plan_cmd, &root);
        assert_eq!(env.exit_code, 0, "{}", env.payload_json);
        assert!(
            env.payload_json
                .contains("\"action\":\"truncate_torn_tail\"")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn extract_json_field(json: &str, key: &str) -> String {
        let needle = format!("\"{key}\":\"");
        let start = json.find(&needle).expect("key present") + needle.len();
        let end = json[start..].find('"').expect("closing quote") + start;
        json[start..end].to_string()
    }
}
