//! DESIGN (bd-k9sj). Independent, read-only replay of the pinned monthly USD profile.
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::cert::{Certificate, DeterminismClass};
use fmine_core::{CodecError, Decoder, Digest32, Encoder, blake3_hash, sha256};
use fmine_ledger::mmr::{leaf_hash, verify_inclusion};
use fmine_object::merkle::fanout16_root;

use super::{VerifyError, parse_digest32_hex, verify_certificate_bytes};
use crate::{escape_json, format_error};

struct Invalid(&'static str);
impl From<CodecError> for Invalid {
    fn from(_: CodecError) -> Self {
        Self("invalid or truncated review frame")
    }
}
type Check<T> = Result<T, Invalid>;
fn require(ok: bool, reason: &'static str) -> Check<()> {
    if ok { Ok(()) } else { Err(Invalid(reason)) }
}

fn ident<'a>(d: &mut Decoder<'a>, max: usize) -> Check<&'a str> {
    let s = d.get_str(max)?;
    require(
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b)),
        "invalid identifier",
    )?;
    Ok(s)
}

// The currency and scale are fixed by this profile. Keep dimensions in the
// leg key even though the final trial balance aggregates them by account.
type Leg<'a> = (&'a str, u8, Vec<(u32, &'a str, &'a str)>);
fn leg<'a>(d: &mut Decoder<'a>) -> Check<Leg<'a>> {
    let account = ident(d, 64)?;
    let side = d.get_u8()?;
    require(
        side <= 1 && d.get_str(16)? == "USD",
        "expected USD debit or credit",
    )?;
    let count = d.get_u32()?;
    require(count <= 8, "too many dimensions")?;
    let mut dims = Vec::new();
    for _ in 0..count {
        let id = d.get_u32()?;
        dims.push((id, ident(d, 64)?, ident(d, 64)?));
    }
    require(dims.windows(2).all(|w| w[0].0 < w[1].0), "dimension order")?;
    Ok((account, side, dims))
}

const OVERFLOW: Invalid = Invalid("exact cents overflow");
#[derive(Default)]
struct Fold<'a> {
    dimensioned: bool,
    totals: BTreeMap<&'a str, [i128; 2]>,
    movements: BTreeSet<&'a str>,
    trace: String,
}

impl<'a> Fold<'a> {
    fn part(
        &mut self,
        bytes: &'a [u8],
        index: usize,
        key: &str,
        feed: &str,
        date: &str,
    ) -> Check<()> {
        let mut d = Decoder::open_frame(bytes, *b"POST", 1, 1)?;
        require(
            ident(&mut d, 64)? == key
                && ident(&mut d, 64)? == feed
                && ident(&mut d, 128)? == key
                && d.get_str(10)? == date,
            "posting slot, split or book differs",
        )?;
        let _label = d.get_str(256)?;
        require(
            d.get_u32()? == 1 && d.get_str(16)? == "USD" && d.get_u8()? == 2,
            "expected only USD cents",
        )?;
        let rows = d.get_u32()?;
        require((1..=128).contains(&rows), "detail count outside 1..128")?;
        let mut wire = 63 + feed.len() + key.len() + 73 * rows as usize;
        require(wire <= 8192, "external detail exceeds 8 KiB")?;
        let mut last = Digest32([0; 32]);
        let mut legs = BTreeMap::new();
        let mut unique = BTreeSet::new();
        let mut net = BTreeMap::<&str, i128>::new();
        for _ in 0..rows {
            let root = Digest32(d.get_fixed()?);
            require(last < root, "detail root order")?;
            last = root;
            let start = bytes.len() - 4 - d.remaining();
            let k = leg(&mut d)?;
            self.dimensioned |= !k.2.is_empty();
            let key_bytes = &bytes[start..bytes.len() - 4 - d.remaining()];
            wire += k.2.len() * 20;
            require(wire <= 8192, "external detail exceeds 8 KiB")?;
            let amount = d.get_i128()?;
            let size = d.get_u32()?;
            require((1..=65_536).contains(&size), "invalid proof count")?;
            let mut previous = None;
            let mut sum = 0_i128;
            for i in 0..size {
                require(
                    d.get_u64()? == u64::from(i) && d.get_u64()? == u64::from(size),
                    "leaf index or size",
                )?;
                let batch = Digest32(d.get_fixed()?);
                let id = ident(&mut d, 128)?;
                let seq = d.get_u32()?;
                let cents = d.get_i128()?;
                let line = (batch, id, seq);
                require(
                    batch != Digest32([0; 32])
                        && cents > 0
                        && previous.is_none_or(|p| p < line)
                        && unique.insert(line),
                    "duplicate or invalid movement line",
                )?;
                previous = Some(line);
                let depth = d.get_u32()?;
                require(depth <= 64, "proof too deep")?;
                let mut path = Vec::new();
                for _ in 0..depth {
                    path.push(Digest32(d.get_fixed()?));
                }
                let mut leaf = Encoder::new_frame(*b"PSTL", 1);
                leaf.put_fixed(b"fmine:post:leaf:v1\0");
                leaf.put_fixed(key_bytes);
                leaf.put_fixed(batch.as_bytes());
                leaf.put_str(id);
                leaf.put_u32(seq);
                leaf.put_i128(cents);
                verify_inclusion(
                    u64::from(i),
                    u64::from(size),
                    &leaf_hash(&leaf.finish()),
                    &root,
                    &path,
                )
                .map_err(|_| Invalid("ledger leaf inclusion"))?;
                sum = sum.checked_add(cents).ok_or(OVERFLOW)?;
                let balance = net.entry(id).or_default();
                *balance = balance
                    .checked_add(if k.1 == 0 { cents } else { -cents })
                    .ok_or(OVERFLOW)?;
                if !self.trace.is_empty() {
                    self.trace.push(',');
                }
                let side = if k.1 == 0 { "debit" } else { "credit" };
                let account = k.0;
                let _ = write!(
                    self.trace,
                    r#"{{"part":{index},"account":"{account}","side":"{side}","cents":"{cents}","movement":"{id}","line":{seq},"ledger_batch":"{batch}","mmr_root":"{root}"}}"#
                );
            }
            require(sum == amount, "detail differs from its leaves")?;
            let total = &mut self.totals.entry(k.0).or_default()[usize::from(k.1)];
            *total = total.checked_add(sum).ok_or(OVERFLOW)?;
            let v = legs.entry(k).or_insert(0_i128);
            *v = v.checked_add(sum).ok_or(OVERFLOW)?;
        }
        for (id, balance) in net {
            require(
                balance == 0 && self.movements.insert(id),
                "unbalanced or repeated movement across parts",
            )?;
        }
        let declared = d.get_u32()? as usize;
        require((1..=32).contains(&declared), "summary count outside 1..32")?;
        require(declared == legs.len(), "summary leg count")?;
        for (k, sum) in legs {
            require(
                leg(&mut d)? == k && d.get_i128()? == sum,
                "summary differs from detail",
            )?;
        }
        require(d.get_u64()? == wire as u64, "external wire size mismatch")?;
        let body_end = bytes.len() - 4 - d.remaining();
        let digest = Digest32(d.get_fixed()?);
        d.finish()?;
        let mut body = Encoder::new_frame(*b"POST", 1);
        body.put_fixed(&bytes[10..body_end]);
        require(blake3_hash(&body.finish()) == digest, "posting digest")
    }
}

type Files = BTreeMap<String, Vec<u8>>;

const DRAFT: &str = "internal-aisc-calendar-draft-v1";
fn source_name(cert: &Certificate) -> &'static str {
    if cert.subject_kind == DRAFT {
        "draft.json"
    } else {
        "activity.json"
    }
}

fn invalid(detail: &str) -> VerifyError {
    VerifyError::Tamper {
        kind: "aisc inputs",
        detail: detail.into(),
    }
}

fn reader(dir: &Path) -> impl FnMut(&str) -> Result<Vec<u8>, VerifyError> + '_ {
    let mut remaining = 64 * 1024 * 1024;
    move |name: &str| {
        use std::io::Read;
        let path = dir.join(name);
        let missing = |e: std::io::Error| VerifyError::MissingOrUnreadable {
            path: path.display().to_string(),
            detail: e.to_string(),
        };
        let meta = std::fs::symlink_metadata(&path).map_err(missing)?;
        if !meta.is_file() || meta.len() > remaining {
            return Err(invalid(
                "expected regular files within the 64 MiB bundle limit",
            ));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .map_err(missing)?
            .take(remaining + 1)
            .read_to_end(&mut bytes)
            .map_err(missing)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| invalid("bundle too large"))?;
        Ok(bytes)
    }
}

fn check_inputs(dir: &Path, expected: Digest32) -> Result<(Certificate, Files), VerifyError> {
    let mut read = reader(dir);
    let cert = verify_certificate_bytes(&read("certificate.fmne")?)?;
    if cert.certificate_digest != expected
        || !matches!(
            cert.subject_kind.as_str(),
            "internal-aisc-full-gold-sold-v1" | DRAFT
        )
        || cert.format_version != 1
        || cert.determinism_class != DeterminismClass::Exact
        || cert.seed_root != 0
        || cert.ledger_anchor.is_some()
        || cert.inputs.len() < 5
    {
        return Err(invalid(
            "unexpected certificate digest, profile or incomplete closure",
        ));
    }
    let parts = cert.inputs.len() - 4;
    let names = [source_name(&cert), "map.fmne"]
        .into_iter()
        .map(String::from)
        .chain((0..parts).map(|i| format!("post-{i:04}.fmne")))
        .chain(["profile.fmne".into(), "sold.oz".into()]);
    let mut files = BTreeMap::new();
    for (input, name) in cert.inputs.iter().zip(names) {
        if input.role != "internal" || input.locator != name {
            return Err(invalid("unexpected or missing review input"));
        }
        let bytes = read(&name)?;
        if sha256(&bytes) != input.sha256 {
            return Err(invalid(&format!("digest differs for {name}")));
        }
        files.insert(name, bytes);
    }
    Ok((cert, files))
}

struct Replay {
    issuer: String,
    details: String,
}

fn replay(cert: &Certificate, files: &Files) -> Check<Replay> {
    let mut d = Decoder::open_frame(&files["profile.fmne"], *b"ASCP", 1, 1)?;
    let book = ident(&mut d, 32)?;
    let issuer = d.get_str(512)?;
    let site = ident(&mut d, 24)?;
    let month = d.get_str(7)?;
    let basis = d.get_str(512)?;
    let feed = ident(&mut d, 64)?;
    let date = d.get_str(10)?;
    let definition = d.get_str(512)?;
    let tag = d.get_str(512)?;
    let generation = d.get_u32()?;
    let native = d.get_fixed::<16>()?;
    let known_at = d.get_u64()?;
    let fa_cert = Digest32(d.get_fixed()?);
    let metric = d.get_str(512)?;
    let sold_claim = escape_json(d.get_str(512)?);
    let source = escape_json(d.get_str(4096)?);
    let locator = escape_json(d.get_str(4096)?);
    let (year, number) = month.split_once('-').ok_or(Invalid("month"))?;
    let year = year.parse::<u16>().map_err(|_| Invalid("year"))?;
    let number = number.parse::<u8>().map_err(|_| Invalid("month"))?;
    require(
        !book.contains(':')
            && !site.contains(':')
            && !issuer.is_empty()
            && !basis.is_empty()
            && definition == "aisc@wgc-2018"
            && parse_digest32_hex(tag).is_ok()
            && month == format!("{year:04}-{number:02}")
            && (1..=12).contains(&number)
            && date.starts_with(&format!("{month}-"))
            && native != [0; 16]
            && fa_cert != Digest32([0; 32])
            && !sold_claim.is_empty()
            && !source.is_empty()
            && !locator.is_empty(),
        "invalid cost scope",
    )?;
    // Rebuild the registered complete, full-project Rule tag used by ACMP.
    let mut rule = Encoder::new_frame(*b"CSTI", 1);
    rule.put_str(issuer);
    rule.put_str(site);
    rule.put_u16(year);
    rule.put_u8(number);
    rule.put_u8(number);
    rule.put_u8(0);
    rule.put_str(basis);
    rule.put_u8(0);
    rule.put_str(definition);
    rule.put_str(tag);
    rule.put_u8(1);
    let mut map = Decoder::open_frame(&files["map.fmne"], *b"ACMP", 1, 1)?;
    let native_period = if cert.subject_kind == DRAFT {
        format!("FY{year:04}-P{number:02}")
    } else {
        month.to_owned()
    };
    require(
        map.get_bytes(16)? == native
            && map.get_str(10)? == native_period
            && map.get_str(64)? == blake3_hash(&rule.finish()).to_hex(),
        "native book, month or declared Rule differs",
    )?;
    let mut treatments = BTreeMap::new();
    for _ in 0..map.get_u64()? {
        let account = map.get_str(512)?;
        let side = map.get_u8()?;
        let item = if side == 0 { "" } else { map.get_str(512)? };
        require(
            side <= 2
                && (side == 0 || !item.is_empty())
                && treatments.insert(account, (side, item)).is_none(),
            "invalid account map",
        )?;
    }
    map.finish()?;
    let mut fold = Fold::default();
    let parts = files.len() - 4;
    for index in 0..parts {
        let suffix = if parts == 1 {
            String::new()
        } else {
            format!(".p{index}")
        };
        let key = format!("fmine1:{book}:extsub:{site}:cost{suffix}:{month}:g{generation}");
        fold.part(
            &files[&format!("post-{index:04}.fmne")],
            index,
            &key,
            feed,
            date,
        )?;
    }
    let draft = cert.subject_kind == DRAFT;
    require(
        !draft || (parts == 1 && !fold.dimensioned),
        "expected one dimensionless FA draft",
    )?;
    let mut cents = 0_i128;
    let mut accounts = String::new();
    let row_field = if cert.subject_kind == DRAFT {
        "draft_leg"
    } else {
        "activity_row"
    };
    let mut items = BTreeMap::new();
    for row in 0..d.get_u64()? {
        let account = ident(&mut d, 64)?;
        let [debit, credit] = fold.totals.remove(account).unwrap_or_default();
        require(
            !draft || ((debit == 0) != (credit == 0)),
            "expected one draft leg per account",
        )?;
        require(
            d.get_i128()? == debit && d.get_i128()? == credit,
            "posting totals differ from activity",
        )?;
        let (side, item) = treatments
            .remove(account)
            .ok_or(Invalid("missing or repeated account"))?;
        let treatment = d.get_str(16)?;
        if side != 0 {
            require(
                items
                    .insert(item, treatment)
                    .is_none_or(|prior| prior == treatment),
                "inconsistent line treatment",
            )?;
        }
        let balance = if side == 2 {
            credit - debit
        } else {
            debit - credit
        };
        let signed = match (side, treatment) {
            (0, "unmapped") | (1 | 2, "excluded") => 0,
            (1 | 2, "cost") => balance,
            (1 | 2, "credit" | "deduction") => -balance,
            _ => return Err(Invalid("account treatment differs from map")),
        };
        cents = cents.checked_add(signed).ok_or(OVERFLOW)?;
        if row != 0 {
            accounts.push(',');
        }
        let item = escape_json(item);
        let _ = write!(
            accounts,
            r#"{{"account":"{account}","{row_field}":{row},"item":"{item}","treatment":"{treatment}","debit_cents":"{debit}","credit_cents":"{credit}","included_cents":"{signed}"}}"#
        );
    }
    d.finish()?;
    require(
        fold.totals.is_empty() && items.values().any(|v| *v != "excluded"),
        "unmatched postings or empty cost population",
    )?;
    let ounces = std::str::from_utf8(&files["sold.oz"])
        .ok()
        .and_then(|v| v.parse::<i128>().ok())
        .filter(|n| *n > 0 && n.to_string().as_bytes() == files["sold.oz"])
        .ok_or(Invalid("invalid sold ounces"))?;
    let denominator = ounces.checked_mul(100).ok_or(OVERFLOW)?;
    let (mut a, mut b) = (cents.checked_abs().ok_or(OVERFLOW)?, denominator);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let rate = format!("{}/{}", cents / a, denominator / a);
    let root = fanout16_root(&cert.inputs.iter().map(|i| i.sha256).collect::<Vec<_>>());
    let output = sha256(format!("aisc@wgc-2018|{root}|USD/oz-sold|{rate}").as_bytes());
    require(
        output == cert.output_digest,
        "recomputed AISC digest differs",
    )?;
    let metric = escape_json(metric);
    let issuer = escape_json(issuer);
    let revision = escape_json(&cert.code_revision);
    let certificate = cert.certificate_digest;
    let activity_hash = sha256(&files[source_name(cert)]);
    let hash_field = if cert.subject_kind == DRAFT {
        "draft_sha256"
    } else {
        "activity_sha256"
    };
    let mapping_hash = sha256(&files["map.fmne"]);
    let lines = fold.trace;
    let basis = escape_json(basis);
    let sold_hash = sha256(&files["sold.oz"]);
    let details = format!(
        r#""integrity":"verified","arithmetic":"verified","confidentiality":"internal","issuer":"{issuer}","code_revision":"{revision}","certificate_digest":"{certificate}","book":"{book}","site":"{site}","month":"{month}","ownership":"full","basis":"{basis}","definition":"{definition}","definition_tag":"{tag}","fa_certificate":"{fa_cert}","{hash_field}":"{activity_hash}","map_sha256":"{mapping_hash}","known_at":{known_at},"metric_receipt":"{metric}","cas_root":"{root}","parts":{parts},"numerator_usd_cents":"{cents}","sold_oz":"{ounces}","sold_claim":"{sold_claim}","sold_source":"{source}","sold_locator":"{locator}","sold_sha256":"{sold_hash}","usd_per_oz_sold":"{rate}","output_digest":"{output}","accounts":[{accounts}],"lines":[{lines}],"no_claim":"Arithmetic under the supplied account treatments. No FA authentication, ledger completeness, posting or review authority.""#
    );
    Ok(Replay { issuer, details })
}

fn profile_difference(expected: &[u8], observed: &[u8]) -> Option<&'static str> {
    let mut a = Decoder::open_frame(expected, *b"ASCP", 1, 1).ok()?;
    let mut b = Decoder::open_frame(observed, *b"ASCP", 1, 1).ok()?;
    for field in [
        "book",
        "issuer",
        "site",
        "month",
        "basis",
        "feed",
        "date",
        "definition",
        "definition_tag",
    ] {
        if a.get_str(512).ok()? != b.get_str(512).ok()? {
            return Some(field);
        }
    }
    None
}

// Compare only the authenticated closure. The regenerated certificate must
// never choose the expected names, hashes, revision or result.
fn compare(
    dir: &Path,
    cert: &Certificate,
    files: &Files,
    fields: &str,
) -> Result<(), (String, u8)> {
    let mut read = reader(dir);
    let header = cert
        .to_bytes()
        .map_err(|_| format_error(&invalid("certificate encoding")))?;
    for (name, expected) in files
        .iter()
        .map(|(n, b)| (n.as_str(), b))
        .chain([("certificate.fmne", &header)])
    {
        let report = |error: VerifyError, suffix: &str, observed: Option<Digest32>| {
            let hash = observed.map_or_else(|| "null".to_owned(), |h| format!(r#""{h}""#));
            crate::format_error_fields(
                &error,
                &format!(
                    r#"{fields}"stage":"comparison","first_differing_path":"{name}{suffix}","expected_sha256":"{}","observed_sha256":{hash},"reference_arithmetic":"verified","#,
                    sha256(expected)
                ),
            )
        };
        let actual = read(name).map_err(|mut e| {
            // Do not copy the reviewer's local paths into a portable comparison.
            if let VerifyError::MissingOrUnreadable { path, .. } = &mut e {
                *path = name.into();
            }
            report(e, "", None)
        })?;
        if &actual == expected {
            continue;
        }
        let hash = sha256(&actual);
        let mut suffix = String::new();
        let reason = match name {
            "profile.fmne" => {
                if let Some(field) = profile_difference(expected, &actual) {
                    suffix = format!("/{field}");
                }
                "cost profile differs"
            }
            "certificate.fmne" => {
                if let Ok(other) = verify_certificate_bytes(&actual) {
                    if cert.code_revision != other.code_revision {
                        suffix = "/code_revision".into();
                    } else if cert.inputs != other.inputs {
                        suffix = "/inputs".into();
                    } else if cert.output_digest != other.output_digest {
                        suffix = "/output_digest".into();
                    }
                }
                "regenerated certificate differs"
            }
            "sold.oz" => "sold ounce denominator differs",
            "map.fmne" => "approved mapping or Rule binding differs",
            n if n.starts_with("post-") => {
                if cert
                    .inputs
                    .iter()
                    .any(|i| i.locator.starts_with("post-") && i.sha256 == hash)
                {
                    "repeated posting batch"
                } else {
                    "posting detail differs"
                }
            }
            _ => "FA evidence differs",
        };
        return Err(report(invalid(reason), &suffix, Some(hash)));
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> (String, u8) {
    let (directory, pin, candidate) = match args {
        [directory, pin] => (directory, pin, None),
        [directory, pin, flag, other] if flag == "--compare" => (directory, pin, Some(other)),
        _ => return format_error(&VerifyError::Usage(
            "expected: fmine-verify aisc <dir> <certificate-digest> [--compare <regenerated-dir>]"
                .into(),
        )),
    };
    let command = if candidate.is_some() {
        "fmine-verify aisc --compare"
    } else {
        "fmine-verify aisc"
    };
    let mut fields = format!(
        r#""kind":"aisc","command":"{command}","receipt":"{}","flags":{{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false}},"live_metal_posting":false,"#,
        escape_json(pin)
    );
    let loaded =
        parse_digest32_hex(pin).and_then(|digest| check_inputs(Path::new(directory), digest));
    let (cert, files) = match loaded {
        Ok(pair) => pair,
        Err(error @ VerifyError::Usage(_)) => return format_error(&error),
        Err(error) => {
            let integrity = if error.exit_code() == 5 {
                "missing_or_unreadable"
            } else {
                "failed"
            };
            return crate::format_error_fields(
                &error,
                &format!(
                    r#"{fields}"stage":"integrity","integrity":"{integrity}","arithmetic":"not_run","#
                ),
            );
        }
    };
    let evidence = if cert.subject_kind == DRAFT {
        "unposted_usd_dry_run"
    } else {
        "retained_activity"
    };
    let _ = write!(fields, r#""evidence":"{evidence}","#);
    match replay(&cert, &files) {
        Ok(Replay { issuer, details }) => {
            let stage = if let Some(other) = candidate {
                let context = format!(r#"{fields}"reference_issuer":"{issuer}","#);
                if let Err(result) = compare(Path::new(other), &cert, &files, &context) {
                    return result;
                }
                "comparison"
            } else {
                "replay"
            };
            (
                format!(
                    r#"{{"status":"verified","exit_code":0,{fields}"stage":"{stage}","first_differing_path":null,{details}}}"#
                ),
                0,
            )
        }
        Err(Invalid(reason)) => (
            format!(
                r#"{{"status":"refused","code":"FMINE-REF-505","exit_code":8,{fields}"stage":"replay","integrity":"input_hashes_verified","arithmetic":"refused","detail":"{reason}"}}"#
            ),
            8,
        ),
    }
}
