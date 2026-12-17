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

mod close;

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
    require(identifier(s), "invalid identifier")?;
    Ok(s)
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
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
    batches: BTreeSet<Digest32>,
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
        trace_lines: bool,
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
                self.batches.insert(batch);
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
                if !trace_lines {
                    continue;
                }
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

// DESIGN (bd-m23m). Independent wire profiles. Neither the supplied directory
// nor the magnitude of the rate chooses the metal, unit or definition.
struct Metric {
    definition: &'static str,
    full: Option<&'static str>,
    attributed: &'static str,
    unit: &'static str,
    quantity_path: &'static str,
}

const GOLD_AISC: Metric = Metric {
    definition: "aisc@wgc-2018",
    full: Some("internal-aisc-full-gold-sold-v1"),
    attributed: "internal-aisc-attributable-gold-sold-v1",
    unit: "oz",
    quantity_path: "sold.oz",
};
const METRICS: &[Metric] = &[
    GOLD_AISC,
    Metric {
        definition: "aic@wgc-2018",
        full: Some("internal-aic-full-gold-sold-v1"),
        attributed: "internal-aic-attributable-gold-sold-v1",
        unit: "oz",
        quantity_path: "sold.oz",
    },
    Metric {
        definition: "tcc.gold@barrick-q2-2026",
        full: None,
        attributed: "internal-tcc-attributable-gold-sold-v1",
        unit: "oz",
        quantity_path: "sold.oz",
    },
    Metric {
        definition: "aisc.gold@barrick-q2-2026",
        full: None,
        attributed: "internal-aisc-barrick-attributable-gold-sold-v1",
        unit: "oz",
        quantity_path: "sold.oz",
    },
    Metric {
        definition: "c1.copper@barrick-q2-2026",
        full: Some("internal-c1-full-copper-sold-v1"),
        attributed: "internal-c1-attributable-copper-sold-v1",
        unit: "lb",
        quantity_path: "sold.lb",
    },
    Metric {
        definition: "aisc.copper@barrick-q2-2026",
        full: Some("internal-aisc-full-copper-sold-v1"),
        attributed: "internal-aisc-attributable-copper-sold-v1",
        unit: "lb",
        quantity_path: "sold.lb",
    },
];

impl Metric {
    fn admits(&self, subject: &str) -> bool {
        self.full == Some(subject)
            || subject == self.attributed
            || (subject == DRAFT && self.definition == GOLD_AISC.definition)
    }
}

// DESIGN (bd-m23m). Only ASCP v2 carries an interest. A canonical, positive
// fraction is part of the approved cost Rule, including an explicit 1/1.
type Interest = Option<(i128, i128)>;
fn profile(bytes: &[u8]) -> Check<(Decoder<'_>, Interest)> {
    let mut d = Decoder::open_frame(bytes, *b"ASCP", 1, 2)?;
    if d.version() == 1 {
        return Ok((d, None));
    }
    let (n, den) = (d.get_i128()?, d.get_i128()?);
    require(n > 0 && n <= den, "invalid ownership share")?;
    require(gcd(n, den) == 1, "ownership share is not reduced")?;
    Ok((d, Some((n, den))))
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn rate(cents: i128, quantity: i128) -> Check<String> {
    require(quantity > 0, "expected positive sold quantity")?;
    let denominator = quantity.checked_mul(100).ok_or(OVERFLOW)?;
    let divisor = gcd(cents.checked_abs().ok_or(OVERFLOW)?, denominator);
    Ok(format!("{}/{}", cents / divisor, denominator / divisor))
}

fn source_name(cert: &Certificate) -> &'static str {
    if cert.subject_kind == DRAFT {
        "draft.json"
    } else {
        "activity.json"
    }
}

fn invalid(detail: &str) -> VerifyError {
    VerifyError::Tamper {
        kind: "cost inputs",
        detail: detail.into(),
    }
}

fn reader(dir: &Path) -> impl FnMut(&str) -> Result<Vec<u8>, VerifyError> + '_ {
    limited_reader(dir, 64 * 1024 * 1024)
}

fn limited_reader(
    dir: &Path,
    mut remaining: u64,
) -> impl FnMut(&str) -> Result<Vec<u8>, VerifyError> + '_ {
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
                "expected a regular file within the input size limit",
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

fn check_inputs(
    dir: &Path,
    expected: Digest32,
    metric: &Metric,
) -> Result<(Certificate, Files), VerifyError> {
    let mut read = reader(dir);
    let cert = verify_certificate_bytes(&read("certificate.fmne")?)?;
    if cert.certificate_digest != expected
        || !METRICS.iter().any(|m| m.admits(&cert.subject_kind))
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
    if !metric.admits(&cert.subject_kind) {
        return Err(VerifyError::Incompatible(
            "certificate is for a different cost definition or sold unit",
        ));
    }
    let parts = cert.inputs.len() - 4;
    let names = [source_name(&cert), "map.fmne"]
        .into_iter()
        .map(String::from)
        .chain((0..parts).map(|i| format!("post-{i:04}.fmne")))
        .chain(["profile.fmne".into(), metric.quantity_path.into()]);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Detail,
    Subtotal,
    Close,
    Bridge,
}

struct Replay<'a> {
    site: Site,
    details: String,
    basis: ReviewBasis<'a>,
    unused_rules: BTreeMap<&'a str, (u8, &'a str)>,
    rows: Vec<Contribution<'a>>,
}

// DESIGN (bd-m23m). Compare the declared source independently of the rule
// and the resulting cost receipt. Activity, postings and sales also have to
// match byte for byte. A different interest alone invalidates the bridge.
#[derive(PartialEq, Eq)]
struct ReviewBasis<'a> {
    interest: Interest,
    book: &'a str,
    issuer: &'a str,
    site: &'a str,
    month: &'a str,
    basis: &'a str,
    native: [u8; 16],
    known_at: u64,
    fa_cert: Digest32,
    sold_claim: &'a str,
    source: &'a str,
    locator: &'a str,
}

struct Contribution<'a> {
    account: &'a str,
    item: &'a str,
    side: u8,
    treatment: &'a str,
    signed: i128,
}

#[derive(PartialEq, Eq)]
struct Scope {
    issuer: String,
    month: String,
    basis: String,
    tag: String,
    attributable: bool,
}

struct Site {
    scope: Scope,
    rule_tag: String,
    name: String,
    book: String,
    native: [u8; 16],
    fa_cert: Digest32,
    batches: BTreeSet<Digest32>,
    cents: i128,
    quantity: i128,
    included_debits: BTreeMap<String, i128>,
    includes_corporate: bool,
    summary: String,
}

fn replay<'a>(
    cert: &Certificate,
    files: &'a Files,
    selected: &Metric,
    mode: Output,
) -> Check<Replay<'a>> {
    let (mut d, interest) = profile(&files["profile.fmne"])?;
    require(
        interest.is_some() == (cert.subject_kind == selected.attributed),
        "certificate and ownership profile disagree",
    )?;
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
    let review_basis = ReviewBasis {
        interest,
        book,
        issuer,
        site,
        month,
        basis,
        native,
        known_at,
        fa_cert,
        sold_claim: d.get_str(512)?,
        source: d.get_str(4096)?,
        locator: d.get_str(4096)?,
    };
    let sold_claim = escape_json(review_basis.sold_claim);
    let source = escape_json(review_basis.source);
    let locator = escape_json(review_basis.locator);
    let (year, number) = month.split_once('-').ok_or(Invalid("month"))?;
    let year = year.parse::<u16>().map_err(|_| Invalid("year"))?;
    let number = number.parse::<u8>().map_err(|_| Invalid("month"))?;
    require(
        !book.contains(':')
            && !site.contains(':')
            && !issuer.is_empty()
            && !basis.is_empty()
            && definition == selected.definition
            && year != 0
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
    // Rebuild the complete Rule tag used by ACMP, including the interest.
    let mut rule = Encoder::new_frame(*b"CSTI", 1);
    rule.put_str(issuer);
    rule.put_str(site);
    rule.put_u16(year);
    rule.put_u8(number);
    rule.put_u8(number);
    let ownership = if let Some((n, den)) = interest {
        rule.put_u8(1);
        rule.put_i128(n);
        rule.put_i128(den);
        format!(r#""ownership":"attributable","ownership_share":"{n}/{den}""#)
    } else {
        rule.put_u8(0);
        r#""ownership":"full""#.to_string()
    };
    rule.put_str(basis);
    rule.put_u8(0);
    rule.put_str(definition);
    rule.put_str(tag);
    rule.put_u8(1);
    let rule_tag = blake3_hash(&rule.finish()).to_hex();
    let mut map = Decoder::open_frame(&files["map.fmne"], *b"ACMP", 1, 1)?;
    let native_period = if cert.subject_kind == DRAFT {
        format!("FY{year:04}-P{number:02}")
    } else {
        month.to_owned()
    };
    require(
        map.get_bytes(16)? == native
            && map.get_str(10)? == native_period
            && map.get_str(64)? == rule_tag,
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
            mode == Output::Detail,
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
    let mut rows = Vec::new();
    let mut included_debits = BTreeMap::new();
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
        // Only net positive, debit-normal costs can support a purchase elimination.
        if mode == Output::Close && side == 1 && treatment == "cost" && signed > 0 {
            included_debits.insert(account.into(), signed);
        }
        if mode == Output::Bridge {
            rows.push(Contribution {
                account,
                item,
                side,
                treatment,
                signed,
            });
        }
        if mode != Output::Detail {
            continue;
        }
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
    let unit = selected.unit;
    let sold = &files[selected.quantity_path];
    let quantity = std::str::from_utf8(sold)
        .ok()
        .and_then(|v| v.parse::<i128>().ok())
        .filter(|n| *n > 0 && n.to_string().as_bytes() == sold.as_slice())
        .ok_or(Invalid("invalid sold quantity"))?;
    let rate = rate(cents, quantity)?;
    let root = fanout16_root(&cert.inputs.iter().map(|i| i.sha256).collect::<Vec<_>>());
    let output = sha256(format!("{definition}|{root}|USD/{unit}-sold|{rate}").as_bytes());
    require(
        output == cert.output_digest,
        "recomputed cost digest differs",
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
    let sold_hash = sha256(sold);
    let details = format!(
        r#""integrity":"verified","arithmetic":"verified","confidentiality":"internal","issuer":"{issuer}","code_revision":"{revision}","certificate_digest":"{certificate}","book":"{book}","site":"{site}","month":"{month}",{ownership},"basis":"{basis}","definition":"{definition}","definition_tag":"{tag}","fa_certificate":"{fa_cert}","{hash_field}":"{activity_hash}","map_sha256":"{mapping_hash}","known_at":{known_at},"metric_receipt":"{metric}","cas_root":"{root}","parts":{parts},"numerator_usd_cents":"{cents}","sold_{unit}":"{quantity}","sold_claim":"{sold_claim}","sold_source":"{source}","sold_locator":"{locator}","sold_sha256":"{sold_hash}","usd_per_{unit}_sold":"{rate}","output_digest":"{output}","accounts":[{accounts}],"lines":[{lines}],"no_claim":"Arithmetic under the supplied account treatments. No FA authentication, ledger completeness, posting or review authority.""#
    );
    // A failed close retains the exact member amounts and pins, without
    // exposing a rate that could be mistaken for the group result.
    let site_rate = if mode == Output::Close {
        String::new()
    } else {
        format!(r#","usd_per_{unit}_sold":"{rate}""#)
    };
    let summary = format!(
        r#"{{"site":"{site}","book":"{book}",{ownership},"certificate_digest":"{certificate}","fa_certificate":"{fa_cert}","known_at":{known_at},"activity_sha256":"{activity_hash}","numerator_usd_cents":"{cents}","sold_{unit}":"{quantity}"{site_rate}}}"#
    );
    Ok(Replay {
        basis: review_basis,
        unused_rules: treatments,
        rows,
        site: Site {
            scope: Scope {
                issuer,
                month: month.into(),
                basis,
                tag: tag.into(),
                attributable: interest.is_some(),
            },
            rule_tag,
            name: site.into(),
            book: book.into(),
            native,
            fa_cert,
            batches: fold.batches,
            cents,
            quantity,
            included_debits,
            includes_corporate: items.get(close::CORPORATE) == Some(&"cost"),
            summary,
        },
        details,
    })
}

fn profile_difference(expected: &[u8], observed: &[u8]) -> Option<&'static str> {
    let (mut a, old) = profile(expected).ok()?;
    let (mut b, new) = profile(observed).ok()?;
    if old != new {
        return Some("ownership");
    }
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
            "sold.lb" => "sold pound denominator differs",
            "map.fmne" => {
                // The map sorts before the profile. Preserve the actual first
                // differing bytes while identifying an observed scope change.
                let observed = read("profile.fmne").ok();
                if observed
                    .as_deref()
                    .and_then(|b| profile_difference(&files["profile.fmne"], b))
                    == Some("ownership")
                {
                    "approved Rule differs and the supplied ownership differs"
                } else {
                    "approved mapping or Rule binding differs"
                }
            }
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

const FLAGS: &str = r#""flags":{"reserve_disclosure_claim":false,"execution_authorized":false,"geotechnical_signoff":false,"regulatory_compliance_claim":false},"live_metal_posting":false"#;

struct Group {
    sites: Vec<Site>,
    cents: i128,
    quantity: i128,
}

// DESIGN (bd-m23m). The close and the unadjusted subtotal have the same
// membership and independence requirements. Never sum site rates.
fn group(args: &[String], metric: &Metric, output: Output) -> Result<Group, VerifyError> {
    use VerifyError::Incompatible;
    let (pairs, extra) = args.as_chunks::<2>();
    if !(2..=16).contains(&pairs.len()) || !extra.is_empty() {
        return Err(VerifyError::Usage(
            "expected 2 to 16 pairs of <directory> <trusted-certificate-digest>".into(),
        ));
    }
    let mut sites = Vec::new();
    let mut batches = BTreeSet::new();
    for [directory, pin] in pairs {
        let (cert, files) = check_inputs(Path::new(directory), parse_digest32_hex(pin)?, metric)?;
        if cert.subject_kind == DRAFT {
            return Err(Incompatible(
                "an unposted draft cannot enter a retained activity subtotal",
            ));
        }
        let mut site = replay(&cert, &files, metric, output)
            .map_err(|e| invalid(e.0))?
            .site;
        if sites.iter().any(|prior: &Site| prior.scope != site.scope) {
            return Err(Incompatible(
                "issuer, month, basis, ownership class or definition differs",
            ));
        }
        if sites.iter().any(|prior| {
            prior.name == site.name
                || prior.book == site.book
                || prior.native == site.native
                || prior.fa_cert == site.fa_cert
        }) || !batches.is_disjoint(&site.batches)
        {
            return Err(Incompatible(
                "repeated site, local or native book, FA certificate or ledger batch",
            ));
        }
        batches.append(&mut site.batches);
        sites.push(site);
    }
    sites.sort_by(|a, b| a.name.cmp(&b.name));
    let mut cents = 0i128;
    let mut quantity = 0i128;
    for site in &sites {
        cents = cents
            .checked_add(site.cents)
            .ok_or(Incompatible("subtotal cents overflow"))?;
        quantity = quantity
            .checked_add(site.quantity)
            .ok_or(Incompatible("subtotal sold quantity overflow"))?;
    }
    Ok(Group {
        sites,
        cents,
        quantity,
    })
}

fn subtotal(args: &[String], metric: &Metric) -> Result<String, VerifyError> {
    let Group {
        sites,
        cents,
        quantity,
    } = group(args, metric, Output::Subtotal)?;
    let scope = &sites[0].scope;
    let ratio = rate(cents, quantity).map_err(|e| VerifyError::Incompatible(e.0))?;
    let unit = metric.unit;
    let rows = sites
        .iter()
        .map(|site| site.summary.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let class = if scope.attributable {
        "attributable"
    } else {
        "full"
    };
    Ok(format!(
        r#""issuer":"{}","month":"{}","basis":"{}","ownership":"{class}","definition":"{}","definition_tag":"{}","site_count":{},"sites":[{rows}],"numerator_usd_cents":"{cents}","sold_{unit}":"{quantity}","usd_per_{unit}_sold":"{ratio}","no_claim":"Supplied sites only. No corporate adjustments, eliminations, completeness, FA authentication or posting authority.""#,
        scope.issuer,
        scope.month,
        scope.basis,
        metric.definition,
        scope.tag,
        sites.len()
    ))
}

// Compare the approved scope first. Equal rates can hide a changed interest
// or offsetting changes in dollars and sold units.
fn check_expected(site: &Site, raw: &str, metric: &Metric) -> Result<(), VerifyError> {
    let usage = || {
        VerifyError::Usage(
            "expected the Rule tag, USD cents and whole sold units from payload.cost_expectation"
                .into(),
        )
    };
    let mut parts = raw.split(':');
    let tag = parts.next().ok_or_else(usage)?;
    let amount = |s: &str| {
        s.parse::<i128>()
            .ok()
            .filter(|n| n.to_string() == s)
            .ok_or_else(usage)
    };
    let cents = amount(parts.next().ok_or_else(usage)?)?;
    let quantity = amount(parts.next().ok_or_else(usage)?)?;
    if quantity <= 0 || parts.next().is_some() || parse_digest32_hex(tag).is_err() {
        return Err(usage());
    }
    if tag != site.rule_tag {
        return Err(VerifyError::Incompatible(
            "worksheet Rule differs in issuer, site, month, ownership, accounting basis or definition",
        ));
    }
    if cents != site.cents {
        return Err(VerifyError::Incompatible(
            "worksheet numerator differs in USD cents",
        ));
    }
    if quantity != site.quantity {
        return Err(VerifyError::Incompatible(if metric.unit == "lb" {
            "worksheet sold pounds differ"
        } else {
            "worksheet sold ounces differ"
        }));
    }
    Ok(())
}

fn bridge(args: &[String], from: &Metric) -> Result<String, VerifyError> {
    use VerifyError::Incompatible;
    let [dir, pin, _, target, other, other_pin] = args else {
        return Err(VerifyError::Usage(
            "expected DIR PIN --bridge DEFINITION DIR PIN".into(),
        ));
    };
    let to = select(target)?;
    if from.unit != to.unit || from.definition == to.definition {
        return Err(Incompatible(
            "choose distinct definitions for the same sold unit",
        ));
    }
    let load = |path: &str, digest: &str, metric| {
        let (cert, files) = check_inputs(Path::new(path), parse_digest32_hex(digest)?, metric)?;
        if cert.subject_kind == DRAFT {
            return Err(Incompatible("a bridge requires retained activity"));
        }
        Ok((cert, files))
    };
    let (a, first) = load(dir, pin, from)?;
    let (b, second) = load(other, other_pin, to)?;
    let left = replay(&a, &first, from, Output::Bridge).map_err(|e| invalid(e.0))?;
    let right = replay(&b, &second, to, Output::Bridge).map_err(|e| invalid(e.0))?;
    if left.basis != right.basis || a.code_revision != b.code_revision {
        return Err(Incompatible(
            "scope, ownership, FA coordinate, sales source or revision differs",
        ));
    }
    if first.len() != second.len()
        || first.iter().any(|(name, bytes)| {
            !matches!(name.as_str(), "map.fmne" | "profile.fmne") && second.get(name) != Some(bytes)
        })
    {
        return Err(Incompatible("activity, postings or sold quantity differs"));
    }
    if left.rows.len() != right.rows.len() || left.unused_rules != right.unused_rules {
        return Err(Incompatible("account population differs"));
    }
    let overflow = || Incompatible("definition difference outside exact range");
    let delta = right
        .site
        .cents
        .checked_sub(left.site.cents)
        .ok_or_else(overflow)?;
    let mut sum = 0_i128;
    let mut changes = Vec::new();
    for (old, new) in left.rows.iter().zip(&right.rows) {
        if (old.account, old.item, old.side) != (new.account, new.item, new.side) {
            return Err(Incompatible("account order, item or positive side differs"));
        }
        if old.treatment == new.treatment {
            continue;
        }
        let change = new.signed.checked_sub(old.signed).ok_or_else(overflow)?;
        sum = sum.checked_add(change).ok_or_else(overflow)?;
        changes.push(format!(
            r#"{{"account":"{}","item":"{}","from":"{}","to":"{}","delta_usd_cents":"{change}"}}"#,
            old.account,
            escape_json(old.item),
            old.treatment,
            new.treatment
        ));
    }
    if sum != delta {
        return Err(Incompatible(
            "account changes do not explain the numerator difference",
        ));
    }
    let unit = from.unit;
    let ratio = rate(delta, left.site.quantity).map_err(|_| overflow())?;
    Ok(format!(
        r#""issuer":"{}","month":"{}","basis":"{}","from_definition":"{}","to_definition":"{}","from_definition_tag":"{}","to_definition_tag":"{}","from":{},"to":{},"changes":[{}],"delta_usd_cents":"{delta}","delta_usd_per_{unit}_sold":"{ratio}","no_claim":"Difference under supplied rules on the same retained inputs. No savings, completeness, posting or approval claim.""#,
        left.site.scope.issuer,
        left.site.scope.month,
        left.site.scope.basis,
        from.definition,
        to.definition,
        left.site.scope.tag,
        right.site.scope.tag,
        left.site.summary,
        right.site.summary,
        changes.join(",")
    ))
}

fn select(definition: &str) -> Result<&'static Metric, VerifyError> {
    METRICS
        .iter()
        .find(|m| m.definition == definition)
        .ok_or_else(|| VerifyError::Usage("unknown monthly cost definition".into()))
}

pub(crate) fn run(args: &[String]) -> (String, u8) {
    let (kind, metric, args) = match args {
        [verb, rest @ ..] if verb == "aisc" => ("aisc", &GOLD_AISC, rest),
        [verb, definition, rest @ ..] if verb == "cost" => {
            let selected = match select(definition) {
                Ok(value) => value,
                Err(error) => return format_error(&error),
            };
            ("cost", selected, rest)
        }
        _ => return format_error(&VerifyError::Usage("expected cost <definition>".into())),
    };
    let requested = if kind == "cost" {
        format!(r#""requested_definition":"{}","#, metric.definition)
    } else {
        String::new()
    };
    let subtotal_mode = args.first().is_some_and(|arg| arg == "--subtotal");
    let close_mode = args.first().is_some_and(|arg| arg == "--close");
    if close_mode || subtotal_mode || args.get(2).is_some_and(|arg| arg == "--bridge") {
        let mut context = String::new();
        let (stage, result) = if close_mode {
            ("close", close::verify(&args[1..], metric, &mut context))
        } else if subtotal_mode {
            ("subtotal", subtotal(&args[1..], metric))
        } else {
            ("bridge", bridge(args, metric))
        };
        let fields = format!(
            r#""kind":"{kind}","command":"fmine-verify {kind} --{stage}",{requested}"stage":"{stage}","confidentiality":"internal",{FLAGS},{context}"#
        );
        return match result {
            Ok(body) => (
                format!(r#"{{"status":"verified","exit_code":0,{fields}{body}}}"#),
                0,
            ),
            Err(error) => crate::format_error_fields(&error, &fields),
        };
    }
    let (directory, pin, candidate, expected) = match args {
        [directory, pin] => (directory, pin, None, None),
        [directory, pin, flag, other] if flag == "--compare" => (directory, pin, Some(other), None),
        [directory, pin, flag, value] if flag == "--expect-cost" => (directory, pin, None, Some(value)),
        _ => return format_error(&VerifyError::Usage(
            "expected: fmine-verify (aisc | cost <definition>) <dir> <certificate-digest> [--compare <regenerated-dir> | --expect-cost <cost_expectation> | --bridge <definition> <dir> <digest>]"
                .into(),
        )),
    };
    let suffix = if candidate.is_some() {
        " --compare"
    } else if expected.is_some() {
        " --expect-cost"
    } else {
        ""
    };
    let mut fields = format!(
        r#""kind":"{kind}","command":"fmine-verify {kind}{suffix}",{requested}"receipt":"{}",{FLAGS},"#,
        escape_json(pin)
    );
    let loaded = parse_digest32_hex(pin)
        .and_then(|digest| check_inputs(Path::new(directory), digest, metric));
    let (cert, files) = match loaded {
        Ok(pair) => pair,
        Err(error @ VerifyError::Usage(_)) => return format_error(&error),
        Err(error) => {
            let integrity = match error.exit_code() {
                3 => "incompatible_profile",
                5 => "missing_or_unreadable",
                _ => "failed",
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
    match replay(&cert, &files, metric, Output::Detail) {
        Ok(Replay { site, details, .. }) => {
            let stage = if let Some(value) = expected {
                if let Err(error) = check_expected(&site, value, metric) {
                    return crate::format_error_fields(
                        &error,
                        &format!(
                            r#"{fields}"stage":"worksheet","reference_arithmetic":"verified","#
                        ),
                    );
                }
                let _ = write!(fields, r#""matched_expectation":"{value}","#);
                "worksheet"
            } else if let Some(other) = candidate {
                let issuer = site.scope.issuer;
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
