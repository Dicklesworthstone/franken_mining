//! DESIGN (bd-k9sj). Internal, single-site monthly review of a retained FA reply.
//! The caller pins the reply and account map independently. No service or authority writes.
//! Determinism: Exact

use std::collections::BTreeMap;
use std::path::Path;

use fmine_claim::{Claim, Confidentiality};
use fmine_core::cert::{Certificate, DeterminismClass, InputDigest};
use fmine_core::{Digest32, Encoder, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::definitions::{
    CostUnit, bundled_registry,
    claims::{CostInput, CostValue, Treatment},
};
use fmine_metrics::guidance::Ownership;
use fmine_object::merkle::fanout16_root;

use super::{AccountCostMap, AccountCostTreatment, CostRows, evaluate_rows};
use crate::client::{ActivityExpectation, certified_activity_rows, draft_rows};
use crate::merkle_fold::build_idempotency_key;
use crate::{
    BookRow, FoldSlotRequest, LedgerOfRecord, SourceMovement, encode_fmt_post_1, fold_slot,
};

/// DESIGN. The local book / native book pairing is declared by the custodian.
/// `classification` covers the movements, native reply and supporting documents.
pub struct AiscReview<'a> {
    pub book: &'a BookRow,
    pub slot: &'a FoldSlotRequest,
    pub movements: &'a [SourceMovement],
    pub expected: ActivityExpectation<'a>,
    pub reply: &'a [u8],
    pub reply_sha256: Digest32,
    pub map: &'a AccountCostMap<'a>,
    pub approved_map_sha256: Digest32,
    pub claims: &'a [Claim<CostInput>],
    pub classification: &'a Confidentiality,
}

/// Internal only. Retain the certificate digest separately from the delivered files.
pub struct AiscPacket {
    pub certificate: Certificate,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn mismatch(detail: &str) -> Refusal {
    Refusal::new(RefusalCode::BasisMismatch105, detail)
}

impl AiscReview<'_> {
    /// Write a fresh internal review directory. Publish the certificate last so
    /// interrupted exports cannot be mistaken for a complete review.
    pub fn export_to(&self, revision: &str, directory: &Path) -> Result<Digest32, Refusal> {
        Self::write(self.export(revision)?, directory)
    }

    /// Retained activity only. The requested definition must match the approved account map.
    pub fn export_cost_to(
        &self,
        revision: &str,
        definition: &str,
        directory: &Path,
    ) -> Result<Digest32, Refusal> {
        Self::write(self.export_cost(revision, definition)?, directory)
    }

    /// Explicit calendar-year convention: FA FYyyyy-Pmm covers calendar yyyy-mm.
    /// Accept only an unposted, independently pinned Original plan.
    pub fn export_calendar_draft_to(
        &self,
        revision: &str,
        directory: &Path,
    ) -> Result<Digest32, Refusal> {
        Self::write(self.export_calendar_draft(revision)?, directory)
    }

    fn write(packet: AiscPacket, directory: &Path) -> Result<Digest32, Refusal> {
        use std::io::Write as _;
        let write_error = |e: std::io::Error| {
            Refusal::new(
                RefusalCode::InputMissingOrUnreadable506,
                format!("cost export: {e}"),
            )
        };
        let mut dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            dir.mode(0o700);
        }
        dir.create(directory).map_err(write_error)?;
        let write = |name: &str, bytes: &[u8]| {
            std::fs::File::create_new(directory.join(name))
                .and_then(|mut file| file.write_all(bytes))
                .map_err(write_error)
        };
        for (name, bytes) in &packet.files {
            write(name, bytes)?;
        }
        let bytes = packet
            .certificate
            .to_bytes()
            .map_err(|_| mismatch("invalid certificate"))?;
        write("certificate.fmne", &bytes)?;
        Ok(packet.certificate.certificate_digest)
    }

    /// Replay the retained trial balance and export only a closed population. The
    /// native reply remains evidence supplied by the caller, never a new FA attestation.
    pub fn export(&self, revision: &str) -> Result<AiscPacket, Refusal> {
        self.export_cost(revision, "aisc@wgc-2018")
    }

    /// Export one declared cost basis. Never infer a metric from a rate or currency.
    pub fn export_cost(&self, revision: &str, definition: &str) -> Result<AiscPacket, Refusal> {
        self.packet(revision, definition, false)
    }

    /// Same declared calendar and draft restrictions as `export_calendar_draft_to`.
    pub fn export_calendar_draft(&self, revision: &str) -> Result<AiscPacket, Refusal> {
        self.packet(revision, "aisc@wgc-2018", true)
    }

    fn packet(&self, revision: &str, definition: &str, draft: bool) -> Result<AiscPacket, Refusal> {
        let internal = Confidentiality::internal();
        if let Some(code) = self.classification.refusal_over(&internal) {
            return Err(Refusal::new(code, "cost bundle exceeds Internal scope"));
        }
        for claim in self.claims {
            claim.verify_export_clearance(&internal)?;
            claim.check_id()?;
        }
        if self.reply.len() > 64 * 1024 * 1024 || sha256(self.reply) != self.reply_sha256 {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "FA reply changed",
            ));
        }
        let slot = self.slot;
        let rows = if draft {
            let key = build_idempotency_key(
                &slot.book_id,
                &slot.slot_kind,
                &slot.site_id,
                &slot.family_or_step,
                &slot.period,
                slot.generation,
            )?;
            draft_rows(self.reply, self.expected, &slot.effective_date, &key)
        } else {
            certified_activity_rows(0, self.reply, self.expected)
        }
        .map_err(|_| {
            mismatch("FA record differs from the selected native coordinate or profile")
        })?;
        let registry = bundled_registry().map_err(|_| mismatch("missing metric registry"))?;
        let receipt = evaluate_rows(
            &registry,
            CostRows {
                scope: self.expected,
                rows: &rows,
                response: self.reply,
                draft,
            },
            self.map,
            self.approved_map_sha256,
            self.claims,
            &internal,
        )?;
        let result = receipt.cost.summary();
        let (metric, metal, sold_file) = match (definition, result.unit) {
            ("aisc@wgc-2018", CostUnit::GoldOunceSold) => ("aisc", "gold", "sold.oz"),
            ("aic@wgc-2018", CostUnit::GoldOunceSold) => ("aic", "gold", "sold.oz"),
            ("tcc.gold@barrick-q2-2026", CostUnit::GoldOunceSold) => ("tcc", "gold", "sold.oz"),
            ("aisc.gold@barrick-q2-2026", CostUnit::GoldOunceSold) => {
                ("aisc-barrick", "gold", "sold.oz")
            }
            ("c1.copper@barrick-q2-2026", CostUnit::CopperPoundSold) => ("c1", "copper", "sold.lb"),
            ("aisc.copper@barrick-q2-2026", CostUnit::CopperPoundSold) => {
                ("aisc", "copper", "sold.lb")
            }
            _ => return Err(mismatch("unsupported cost definition or sold unit")),
        };
        let scope = &result.scope;
        let period = scope.period;
        let month = format!("{:04}-{:02}", period.year, period.first_month);
        let native_period = if draft {
            format!("FY{:04}-P{:02}", period.year, period.first_month)
        } else {
            month.clone()
        };
        let native = self.expected;
        if self.book.ledger_of_record != LedgerOfRecord::Fa
            || self.book.book_id != slot.book_id
            || self.book.site != slot.site_id
            || scope.subject != slot.site_id
            || (draft && scope.ownership != Ownership::Full)
            || period.first_month != period.last_month
            || slot.period != month
            || !slot.effective_date.starts_with(&format!("{month}-"))
            || slot.family_or_step != "cost"
            || slot.slot_kind != "extsub"
            || slot.unit_decimals.len() != 1
            || slot.unit_decimals.get("USD") != Some(&2)
            || native.native_book == [0; 16]
            || native.certificate == Digest32([0; 32])
            || native.period != native_period
            || result.definition != definition
            || !result.declared_complete
            || result.primary_metal_share.is_some()
            || result.quantity.den() != 1
            || result.quantity.num() <= 0
            || result.quantity.num().checked_mul(100).is_none()
            || self.map.rules.keys().any(|key| key.len() > 512)
        {
            return Err(mismatch(
                "requires a matching definition, month, FA book, USD cents and whole sold units. Drafts require full-project gold AISC",
            ));
        }
        let sold = self
            .claims
            .iter()
            .find(|c| {
                matches!(
                    (result.unit, &c.value.value),
                    (CostUnit::GoldOunceSold, CostValue::SoldOunces(_))
                        | (CostUnit::CopperPoundSold, CostValue::SoldPounds(_))
                )
            })
            .ok_or_else(|| mismatch("missing sold quantity Claim"))?;
        let [source] = sold.anchors.as_slice() else {
            return Err(mismatch("one source for the sold quantity is required"));
        };
        // The definition and the file name bind the integer to the same sold unit.
        let quantity = result.quantity.num().to_string().into_bytes();
        if sha256(&quantity).0 != source.artifact_sha256
            || source.artifact_path.is_empty()
            || source.artifact_path.len() > 4096
            || source.locator.is_empty()
            || source.locator.len() > 4096
        {
            return Err(mismatch(
                "sold quantity source must hash the exact integer count",
            ));
        }
        let folded = fold_slot(slot, self.movements)?;
        if draft
            && (folded.batches.len() != 1
                || folded
                    .total_folded_by_leg
                    .keys()
                    .any(|k| !k.dimensions.is_empty()))
        {
            return Err(mismatch("one dimensionless batch per FA draft is required"));
        }
        let mut totals = BTreeMap::<&str, [i128; 2]>::new();
        for (leg, amount) in &folded.total_folded_by_leg {
            let value = &mut totals.entry(&leg.account).or_default()[usize::from(leg.side.tag())];
            *value = value
                .checked_add(*amount)
                .ok_or_else(|| mismatch("account total overflow"))?;
        }
        // DESIGN (bd-m23m). The approved Rule binds the same interest on the
        // retained costs and sold quantities. Both are already on that basis.
        // Keep full-project and calendar draft packets byte-compatible.
        let mut profile = match scope.ownership {
            Ownership::Full => Encoder::new_frame(*b"ASCP", 1),
            Ownership::Attributable { share } => {
                let mut frame = Encoder::new_frame(*b"ASCP", 2);
                frame.put_i128(share.num());
                frame.put_i128(share.den());
                frame
            }
        };
        for value in [
            &slot.book_id,
            &scope.issuer,
            &slot.site_id,
            &month,
            &scope.basis,
            &slot.feed,
            &slot.effective_date,
            &result.definition,
            &result.definition_tag,
        ] {
            if value.is_empty() || value.len() > 512 {
                return Err(mismatch("cost profile field outside bounds"));
            }
            profile.put_str(value);
        }
        profile.put_u32(slot.generation);
        profile.put_fixed(&native.native_book);
        profile.put_u64(native.known_at);
        profile.put_fixed(native.certificate.as_bytes());
        profile.put_str(receipt.cost.digest());
        profile.put_str(&sold.claim_id.to_string());
        profile.put_str(&source.artifact_path);
        profile.put_str(&source.locator);
        profile.put_u64(receipt.accounts.len() as u64);
        for decision in &receipt.accounts {
            let row = decision.row;
            if row.account.len() > 64
                || !row
                    .account
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            {
                return Err(mismatch(
                    "FA account is outside the posting identifier domain",
                ));
            }
            let pair = [row.debit_usd_cents, row.credit_usd_cents];
            if totals.remove(row.account.as_str()).unwrap_or_default() != pair {
                return Err(mismatch(
                    "folded debits or credits differ from the FA activity row",
                ));
            }
            profile.put_str(&row.account);
            profile.put_i128(pair[0]);
            profile.put_i128(pair[1]);
            let treatment = match decision.treatment {
                AccountCostTreatment::Exclude => "unmapped",
                AccountCostTreatment::Map { item, .. } => result
                    .contributions
                    .iter()
                    .find(|line| line.item == item)
                    .map(|line| line.treatment.as_str())
                    .ok_or_else(|| mismatch("mapped account has no cost contribution"))?,
            };
            profile.put_str(treatment);
        }
        if !totals.is_empty()
            || result
                .contributions
                .iter()
                .all(|c| c.treatment == Treatment::Excluded)
        {
            return Err(mismatch("unmatched account or no admitted cost line"));
        }
        let mut files = BTreeMap::from([
            (
                if draft { "draft.json" } else { "activity.json" }.to_string(),
                self.reply.to_vec(),
            ),
            ("map.fmne".into(), receipt.approved_mapping_bytes),
            ("profile.fmne".into(), profile.finish()),
            (sold_file.into(), quantity),
        ]);
        for (index, batch) in folded.batches.iter().enumerate() {
            files.insert(format!("post-{index:04}.fmne"), encode_fmt_post_1(batch)?);
        }
        let inputs: Vec<_> = files
            .iter()
            .map(|(name, bytes)| InputDigest::new("internal", name, sha256(bytes)))
            .collect();
        let root = fanout16_root(&inputs.iter().map(|i| i.sha256).collect::<Vec<_>>());
        let rate = result.usd_per_unit;
        let output = format!(
            "{definition}|{root}|{}-sold|{}/{}",
            result.unit.rate_unit(),
            rate.num(),
            rate.den()
        );
        let class = match scope.ownership {
            Ownership::Full => "full",
            Ownership::Attributable { .. } => "attributable",
        };
        let certificate = Certificate::build(
            if draft {
                "internal-aisc-calendar-draft-v1".to_string()
            } else {
                format!("internal-{metric}-{class}-{metal}-sold-v1")
            },
            revision,
            DeterminismClass::Exact,
            0,
            inputs,
            sha256(output.as_bytes()),
            None,
        )
        .map_err(|_| mismatch("invalid cost certificate closure"))?;
        let header = certificate
            .to_bytes()
            .map_err(|_| mismatch("invalid certificate"))?;
        if files
            .values()
            .fold(header.len(), |n, b| n.saturating_add(b.len()))
            > 64 * 1024 * 1024
        {
            return Err(mismatch("cost bundle exceeds 64 MiB"));
        }
        Ok(AiscPacket { certificate, files })
    }
}
