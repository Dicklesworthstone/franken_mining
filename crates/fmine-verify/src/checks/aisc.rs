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

fn check_inputs(dir: &Path, expected: Digest32) -> Result<(Certificate, Files), VerifyError> {
    let invalid = |detail: &str| VerifyError::Tamper {
        kind: "aisc inputs",
        detail: detail.into(),
    };
    let mut remaining = 64 * 1024 * 1024;
    let mut read = |name: &str| {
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
    };
    let cert = verify_certificate_bytes(&read("certificate.fmne")?)?;
    if cert.certificate_digest != expected
        || cert.subject_kind != "internal-aisc-full-gold-sold-v1"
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
    let names = ["activity.json", "map.fmne"]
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

fn replay(cert: &Certificate, files: &Files) -> Check<String> {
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
    require(
        map.get_bytes(16)? == native
            && map.get_str(7)? == month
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
    let mut cents = 0_i128;
    let mut accounts = String::new();
    let mut items = BTreeMap::new();
    for row in 0..d.get_u64()? {
        let account = ident(&mut d, 64)?;
        let [debit, credit] = fold.totals.remove(account).unwrap_or_default();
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
            r#"{{"account":"{account}","activity_row":{row},"item":"{item}","treatment":"{treatment}","debit_cents":"{debit}","credit_cents":"{credit}","included_cents":"{signed}"}}"#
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
    let activity_hash = sha256(&files["activity.json"]);
    let mapping_hash = sha256(&files["map.fmne"]);
    let lines = fold.trace;
    let basis = escape_json(basis);
    let sold_hash = sha256(&files["sold.oz"]);
    Ok(format!(
        r#"{{"status":"verified","kind":"aisc","integrity":"verified","arithmetic":"verified","confidentiality":"internal","issuer":"{issuer}","code_revision":"{revision}","certificate_digest":"{certificate}","book":"{book}","site":"{site}","month":"{month}","ownership":"full","basis":"{basis}","definition":"{definition}","definition_tag":"{tag}","fa_certificate":"{fa_cert}","activity_sha256":"{activity_hash}","map_sha256":"{mapping_hash}","known_at":{known_at},"metric_receipt":"{metric}","cas_root":"{root}","parts":{parts},"numerator_usd_cents":"{cents}","sold_oz":"{ounces}","sold_claim":"{sold_claim}","sold_source":"{source}","sold_locator":"{locator}","sold_sha256":"{sold_hash}","usd_per_oz_sold":"{rate}","output_digest":"{output}","accounts":[{accounts}],"lines":[{lines}],"no_claim":"Arithmetic under the supplied account treatments. No FA authentication, ledger completeness, posting or review authority."}}"#
    ))
}

pub(crate) fn run(args: &[String]) -> (String, u8) {
    let [directory, pin] = args else {
        return format_error(&VerifyError::Usage(
            "expected: fmine-verify aisc <dir> <certificate-digest>".into(),
        ));
    };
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
                &format!(r#""integrity":"{integrity}","arithmetic":"not_run","#),
            );
        }
    };
    match replay(&cert, &files) {
        Ok(json) => (json, 0),
        Err(Invalid(reason)) => (
            format!(
                r#"{{"status":"refused","code":"FMINE-REF-505","exit_code":8,"integrity":"input_hashes_verified","arithmetic":"refused","detail":"{reason}"}}"#
            ),
            8,
        ),
    }
}
