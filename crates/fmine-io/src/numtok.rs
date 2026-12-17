//! Exact lexical inputs for cited disclosure lint (BD-345.S1). Tokens describe printed syntax, never infer
//! a metric, ownership basis or truth. Offsets are UTF-8 byte boundaries into the unchanged input. Numeric
//! precision comes from printed digits; neither a hedge nor a trailing zero invents a wider tolerance.

pub type Span = (usize, usize);

pub mod equality;

/// `mantissa / 10^scale`, without floating point. Trailing decimal places remain significant in `step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dec {
    pub mantissa: i128,
    pub scale: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleWord {
    Thousand,
    Million,
    Billion,
}

impl ScaleWord {
    const fn power(self) -> u32 {
        match self {
            Self::Thousand => 3,
            Self::Million => 6,
            Self::Billion => 9,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Usd,
    Cad,
    Aud,
    Eur,
    Gbp,
    Dollar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitTok {
    UsdPerOz,
    UsdPerLb,
    UsdPerTonne,
    DollarPerOz,
    DollarPerLb,
    Oz,
    Lb,
    Tonne,
    Koz,
    Moz,
    Kt,
    GramsPerTonne,
    Millimetre,
    Centimetre,
    Metre,
    Kilometre,
    Hectare,
    SquareMetre,
    SquareKilometre,
    CubicMetre,
    Percent,
    Usd,
    Mlb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BasisTok {
    Attributable,
    Hundred,
    Unprinted,
    PerOzSold,
    PerOzProduced,
    PerLbSold,
    PerLbProduced,
    ByProduct,
    CoProduct,
    GoldOunces,
    Geo,
    NonGaap,
    Scorecard,
}

impl BasisTok {
    #[must_use]
    pub const fn is_ownership(self) -> bool {
        matches!(self, Self::Attributable | Self::Hundred | Self::Unprinted)
    }

    #[must_use]
    pub const fn is_denominator(self) -> bool {
        matches!(
            self,
            Self::PerOzSold | Self::PerOzProduced | Self::PerLbSold | Self::PerLbProduced
        )
    }

    #[must_use]
    pub const fn is_credit(self) -> bool {
        matches!(self, Self::ByProduct | Self::CoProduct)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodTok {
    Quarter { q: u8, year: Option<u16> },
    Half { h: u8, year: Option<u16> },
    NineMonths { year: Option<u16> },
    Fy { year: u16 },
    YearRange { from: u16, to: u16 },
    ThreeYear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hedge {
    About,
    CloseTo,
    Approximately,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberToken {
    pub span: Span,
    pub raw: String,
    pub value: Dec,
    pub step: Dec,
    pub scale_word: Option<ScaleWord>,
    pub currency: Option<Currency>,
    pub unit: Option<UnitTok>,
    /// Values and steps of percentages stay in percentage points, not fractions.
    pub percent: bool,
    pub paren_negative: bool,
    pub hedge: Option<Hedge>,
    pub range_with: Option<Dec>,
    pub range_step: Option<Dec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Number(NumberToken),
    Basis {
        span: Span,
        kind: BasisTok,
    },
    Period {
        span: Span,
        kind: PeriodTok,
    },
    Unit {
        span: Span,
        kind: UnitTok,
    },
    /// A number-shaped input outside the exact grammar remains visible to a fail-closed consumer.
    UnsupportedNumber {
        span: Span,
        raw: String,
        reason: &'static str,
    },
}

impl Token {
    #[must_use]
    pub const fn span(&self) -> Span {
        match self {
            Self::Number(n) => n.span,
            Self::Basis { span, .. }
            | Self::Period { span, .. }
            | Self::Unit { span, .. }
            | Self::UnsupportedNumber { span, .. } => *span,
        }
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
fn after_word(text: &str, at: usize) -> bool {
    text.get(at..)
        .and_then(|s| s.chars().next())
        .is_some_and(word)
}
fn start_boundary(text: &str, at: usize) -> bool {
    text.get(..at)
        .and_then(|s| s.chars().next_back())
        .is_none_or(|c| !word(c) && c != '.' && c != ',')
}
fn spaces(text: &str, mut at: usize) -> usize {
    while let Some(c) = text
        .get(at..)
        .and_then(|s| s.chars().next())
        .filter(|c| c.is_whitespace())
    {
        at += c.len_utf8();
    }
    at
}
fn prefix(text: &str, at: usize, literal: &str) -> Option<usize> {
    let end = at.checked_add(literal.len())?;
    text.get(at..end)
        .filter(|s| s.eq_ignore_ascii_case(literal))
        .map(|_| end)
}
/// Matches registered words, allowing whitespace variation but never a substring of a longer word.
fn phrase(text: &str, at: usize, literal: &str) -> Option<usize> {
    let mut end = at;
    for (i, part) in literal.split(' ').enumerate() {
        if i != 0 {
            let next = spaces(text, end);
            if next == end {
                return None;
            }
            end = next;
        }
        end = prefix(text, end, part)?;
    }
    (!after_word(text, end)).then_some(end)
}

fn basis(text: &str, at: usize) -> Option<(usize, BasisTok)> {
    use BasisTok as B;
    [
        ("ownership basis unprinted", B::Unprinted),
        ("unprinted ownership", B::Unprinted),
        ("compensation-adjusted", B::Scorecard),
        ("api scorecard", B::Scorecard),
        ("per ounce produced", B::PerOzProduced),
        ("per oz produced", B::PerOzProduced),
        ("per ounce sold", B::PerOzSold),
        ("per oz sold", B::PerOzSold),
        ("per pound produced", B::PerLbProduced),
        ("per lb produced", B::PerLbProduced),
        ("per pound sold", B::PerLbSold),
        ("per lb sold", B::PerLbSold),
        ("gold equivalent", B::Geo),
        ("gold-equivalent", B::Geo),
        ("geo", B::Geo),
        ("gold ounces", B::GoldOunces),
        ("ounces of gold", B::GoldOunces),
        ("100% basis", B::Hundred),
        ("100 % basis", B::Hundred),
        ("100 percent basis", B::Hundred),
        ("consolidated", B::Hundred),
        ("attributable", B::Attributable),
        ("equity share", B::Attributable),
        ("by-product", B::ByProduct),
        ("by product", B::ByProduct),
        ("co-product", B::CoProduct),
        ("co product", B::CoProduct),
        ("coproduct", B::CoProduct),
        ("non-gaap", B::NonGaap),
    ]
    .into_iter()
    .find_map(|(p, k)| phrase(text, at, p).map(|end| (end, k)))
}

fn four_year(text: &str, at: usize) -> Option<(usize, u16)> {
    let end = at.checked_add(4)?;
    let value = text.get(at..end)?;
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = value.parse::<u16>().ok()?;
    (year >= 1000).then_some((end, year))
}
fn following_year(text: &str, at: usize) -> (usize, Option<u16>) {
    let mut next = spaces(text, at);
    if next == at {
        return (at, None);
    }
    if let Some(end) = phrase(text, next, "of") {
        next = spaces(text, end);
    }
    // A period label can precede a quantity directly. Only consume a bare
    // year, never the first four digits of an amount or a numeric range.
    match four_year(text, next).filter(|&(end, _)| {
        if after_word(text, end) || !amount(text, next, None).is_some_and(|n| n.span().1 == end) {
            return false;
        }
        !range_operand(text, end)
            .and_then(|right| text.as_bytes().get(right))
            .is_some_and(u8::is_ascii_digit)
    }) {
        Some((end, year)) => (end, Some(year)),
        None => (at, None),
    }
}

fn period(text: &str, at: usize) -> Option<(usize, PeriodTok)> {
    for p in ["three-year", "three year"] {
        if let Some(end) = phrase(text, at, p) {
            return Some((end, PeriodTok::ThreeYear));
        }
    }
    for (p, q) in [
        ("first quarter", 1),
        ("second quarter", 2),
        ("third quarter", 3),
        ("fourth quarter", 4),
    ] {
        if let Some(end) = phrase(text, at, p) {
            let (end, year) = following_year(text, end);
            return Some((end, PeriodTok::Quarter { q, year }));
        }
    }
    for (p, h) in [("first half", 1), ("second half", 2)] {
        if let Some(end) = phrase(text, at, p) {
            let (end, year) = following_year(text, end);
            return Some((end, PeriodTok::Half { h, year }));
        }
    }
    for p in ["first nine months", "nine months"] {
        if let Some(end) = phrase(text, at, p) {
            let (end, year) = following_year(text, end);
            return Some((end, PeriodTok::NineMonths { year }));
        }
    }
    // An undated `9M` remains the existing numeric nine-million token. Only an explicit year
    // disambiguates this abbreviation from the amount/scale grammar.
    if let Some(end) = prefix(text, at, "9M") {
        if let Some((end, year)) = four_year(text, end).filter(|(end, _)| !after_word(text, *end)) {
            return Some((end, PeriodTok::NineMonths { year: Some(year) }));
        }
        let (end, year) = following_year(text, end);
        if year.is_some() {
            return Some((end, PeriodTok::NineMonths { year }));
        }
    }
    if let Some(end) = prefix(text, at, "FY")
        && let Some((end, year)) =
            four_year(text, spaces(text, end)).filter(|(end, _)| !after_word(text, *end))
    {
        return Some((end, PeriodTok::Fy { year }));
    }
    for q in 1..=4 {
        if let Some(end) = phrase(text, at, &format!("Q{q}")) {
            let (end, year) = following_year(text, end);
            return Some((end, PeriodTok::Quarter { q, year }));
        }
    }
    for h in 1..=2 {
        if let Some(end) = phrase(text, at, &format!("H{h}")) {
            let (end, year) = following_year(text, end);
            return Some((end, PeriodTok::Half { h, year }));
        }
    }
    let (end, year) = four_year(text, at)?;
    let next = spaces(text, end);
    if let Some(end) = phrase(text, next, "9M") {
        return Some((end, PeriodTok::NineMonths { year: Some(year) }));
    }
    for q in 1..=4 {
        if let Some(end) = phrase(text, next, &format!("Q{q}")) {
            return Some((
                end,
                PeriodTok::Quarter {
                    q,
                    year: Some(year),
                },
            ));
        }
    }
    for h in 1..=2 {
        if let Some(end) = phrase(text, next, &format!("H{h}")) {
            return Some((
                end,
                PeriodTok::Half {
                    h,
                    year: Some(year),
                },
            ));
        }
    }
    if let Some(end) = phrase(text, next, "FY") {
        return Some((end, PeriodTok::Fy { year }));
    }
    let separator = text.get(next..)?.chars().next()?;
    if !matches!(separator, '-' | '–' | '—') {
        return None;
    }
    let right = spaces(text, next + separator.len_utf8());
    let digits = text
        .get(right..)?
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    let end = right + digits;
    if after_word(text, end) {
        return None;
    }
    let to = match digits {
        4 => text.get(right..end)?.parse::<u16>().ok()?,
        2 => (year / 100) * 100 + text.get(right..end)?.parse::<u16>().ok()?,
        _ => return None,
    };
    // Both year endpoints must be bare integers. Let the amount grammar own
    // decimal digits, grouping, scales, currencies and units on the upper end.
    if to < year || amount(text, right, None)?.span().1 != end {
        return None;
    }
    Some((end, PeriodTok::YearRange { from: year, to }))
}

fn currency_at(text: &str, at: usize) -> Option<(usize, Currency)> {
    use Currency as C;
    [
        ("US$", C::Usd),
        ("USD", C::Usd),
        ("C$", C::Cad),
        ("CAD", C::Cad),
        ("A$", C::Aud),
        ("AUD", C::Aud),
        ("EUR", C::Eur),
        ("€", C::Eur),
        ("GBP", C::Gbp),
        ("£", C::Gbp),
        ("$", C::Dollar),
    ]
    .into_iter()
    .find_map(|(p, c)| prefix(text, at, p).map(|end| (end, c)))
}

/// Only whole currency codes can trail a quantity. A symbol or a code
/// introducing the next number belongs to that number instead.
fn currency_suffix(text: &str, at: usize) -> Option<(usize, Currency)> {
    let (end, currency) = currency_at(text, at)?;
    if !text[at..end].bytes().all(|b| b.is_ascii_alphabetic()) || after_word(text, end) {
        return None;
    }
    // A hyphen may separate endpoints ("5 CAD-8 AUD"). An explicit plus
    // or Unicode minus before the next digits unambiguously starts a price.
    let next = text[end..].trim_start();
    let next = next.strip_prefix(['+', '−']).unwrap_or(next).trim_start();
    if next
        .strip_prefix('.')
        .unwrap_or(next)
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_digit)
    {
        return None;
    }
    Some((end, currency))
}

fn unit(text: &str, at: usize) -> Option<(usize, UnitTok)> {
    use UnitTok as U;
    [
        ("US$/tonne", U::UsdPerTonne),
        ("USD/tonne", U::UsdPerTonne),
        ("US$/oz", U::UsdPerOz),
        ("USD/oz", U::UsdPerOz),
        ("US$/lb", U::UsdPerLb),
        ("USD/lb", U::UsdPerLb),
        ("$/oz", U::DollarPerOz),
        ("$/lb", U::DollarPerLb),
        ("grams per tonne", U::GramsPerTonne),
        ("g/t", U::GramsPerTonne),
        ("percent", U::Percent),
        ("per cent", U::Percent),
        ("%", U::Percent),
        ("koz", U::Koz),
        ("moz", U::Moz),
        ("mlb", U::Mlb),
        ("kt", U::Kt),
        ("oz", U::Oz),
        ("ounces", U::Oz),
        ("lb", U::Lb),
        ("pounds", U::Lb),
        ("tonnes", U::Tonne),
        ("tonne", U::Tonne),
        ("meters", U::Metre),
        ("meter", U::Metre),
        ("metres", U::Metre),
        ("metre", U::Metre),
        ("USD", U::Usd),
    ]
    .into_iter()
    .find_map(|(p, u)| phrase(text, at, p).map(|end| (end, u)))
}

const DIMENSIONS: &[(&str, UnitTok)] = &[
    ("mm", UnitTok::Millimetre),
    ("cm", UnitTok::Centimetre),
    ("m", UnitTok::Metre),
    ("km", UnitTok::Kilometre),
    ("ha", UnitTok::Hectare),
    ("m²", UnitTok::SquareMetre),
    ("m2", UnitTok::SquareMetre),
    ("km²", UnitTok::SquareKilometre),
    ("km2", UnitTok::SquareKilometre),
    ("m³", UnitTok::CubicMetre),
    ("m3", UnitTok::CubicMetre),
];

/// SI symbols are case sensitive. A lowercase m before an explicit unit (9m USD,
/// 3m tonnes) still belongs to the scale grammar. No physical unit rescales digits.
fn dimension(text: &str, at: usize) -> Option<(usize, UnitTok)> {
    let rest = text.get(at..)?;
    for &(symbol, kind) in DIMENSIONS {
        if !rest.starts_with(symbol) {
            continue;
        }
        let end = at + symbol.len();
        if after_word(text, end) {
            continue;
        }
        if kind == UnitTok::Metre {
            let next = spaces(text, end);
            if unit(text, next).is_some_and(|(_, u)| u != UnitTok::Usd)
                || currency_suffix(text, next).is_some()
            {
                return None;
            }
        }
        return Some((end, kind));
    }
    None
}

fn scale(text: &str, at: usize) -> Option<(usize, ScaleWord)> {
    use ScaleWord as S;
    [
        ("thousand", S::Thousand),
        ("million", S::Million),
        ("billion", S::Billion),
        ("k", S::Thousand),
        ("m", S::Million),
        ("bn", S::Billion),
        ("b", S::Billion),
    ]
    .into_iter()
    .find_map(|(p, s)| phrase(text, at, p).map(|end| (end, s)))
}

fn scaled(decimal: Dec, power: u32) -> Option<Dec> {
    if decimal.scale >= power {
        Some(Dec {
            mantissa: decimal.mantissa,
            scale: decimal.scale - power,
        })
    } else {
        Some(Dec {
            mantissa: decimal
                .mantissa
                .checked_mul(10_i128.checked_pow(power - decimal.scale)?)?,
            scale: 0,
        })
    }
}

// Only typographic digit separators may join groups across whitespace.
// Ordinary spaces, tabs and line breaks often separate columns or operands.
const GROUP_SPACES: [char; 3] = ['\u{a0}', '\u{2009}', '\u{202f}'];

fn exact_decimal(raw: &str, negative: bool) -> Option<(Dec, Dec)> {
    let mut parts = raw.split('.');
    let integer = parts.next()?;
    let fraction = parts.next().unwrap_or("");
    if parts.next().is_some() {
        return None;
    }
    if let Some(separator) = integer.chars().find(|c| !c.is_ascii_digit()) {
        let mut groups = integer.split(separator);
        let first = groups.next()?;
        if (separator != ',' && !GROUP_SPACES.contains(&separator))
            || !(1..=3).contains(&first.len())
            || groups.any(|g| g.len() != 3 || !g.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
    }
    let scale = u32::try_from(fraction.len()).ok()?;
    if scale > 38 {
        return None;
    }
    let mut mantissa = 0_u128;
    let mut n = 0;
    for digit in integer
        .bytes()
        .filter(u8::is_ascii_digit)
        .chain(fraction.bytes())
    {
        if !digit.is_ascii_digit() {
            return None;
        }
        mantissa = mantissa
            .checked_mul(10)?
            .checked_add(u128::from(digit - b'0'))?;
        n += 1;
    }
    if n == 0 {
        return None;
    }
    let mantissa = if negative && mantissa == (i128::MAX as u128) + 1 {
        i128::MIN
    } else {
        let positive = i128::try_from(mantissa).ok()?;
        if negative { -positive } else { positive }
    };
    Some((Dec { mantissa, scale }, Dec { mantissa: 1, scale }))
}

fn unsupported(text: &str, start: usize, end: usize, reason: &'static str) -> Token {
    Token::UnsupportedNumber {
        span: (start, end),
        raw: text[start..end].to_string(),
        reason,
    }
}

/// Parse one amount. `inherited` only supplies an explicitly printed range's common currency.
fn amount(text: &str, start: usize, inherited: Option<Currency>) -> Option<Token> {
    let mut at = start;
    let mut hedge = None;
    for (p, h) in [
        ("approximately", Hedge::Approximately),
        ("close to", Hedge::CloseTo),
        ("about", Hedge::About),
    ] {
        if let Some(end) = phrase(text, at, p) {
            hedge = Some(h);
            at = spaces(text, end);
            break;
        }
    }
    let paren_negative = text.get(at..)?.starts_with('(');
    if paren_negative {
        at = spaces(text, at + 1);
    }
    let mut negative = paren_negative;
    let mut explicit_sign = false;
    if let Some(c) = text
        .get(at..)?
        .chars()
        .next()
        .filter(|c| matches!(c, '-' | '−' | '+'))
    {
        negative = c != '+';
        explicit_sign = true;
        at = spaces(text, at + c.len_utf8());
    }
    let mut currency = None;
    if let Some((end, c)) = currency_at(text, at) {
        currency = Some(c);
        at = spaces(text, end);
    }
    if !explicit_sign
        && let Some(c) = text
            .get(at..)?
            .chars()
            .next()
            .filter(|c| matches!(c, '-' | '−' | '+'))
    {
        negative = c != '+';
        explicit_sign = true;
        at = spaces(text, at + c.len_utf8());
    }
    let number_start = at;
    while let Some(&b) = text.as_bytes().get(at) {
        if b.is_ascii_digit() {
            at += 1;
            continue;
        }
        if matches!(b, b',' | b'.')
            && text
                .as_bytes()
                .get(at + 1)
                .is_some_and(|next| next.is_ascii_digit() || *next == b',' || *next == b'.')
        {
            at += 1;
            continue;
        }
        // A four-digit year followed by a space and another quantity is
        // distinct from a grouped amount (e.g. a year before 100% basis).
        if !b.is_ascii()
            && at > number_start
            && text.as_bytes()[at - 1].is_ascii_digit()
            && !(at - number_start == 4
                && text[number_start..at].bytes().all(|b| b.is_ascii_digit()))
            && let Some(gap) = text[at..]
                .chars()
                .next()
                .filter(|c| GROUP_SPACES.contains(c))
            && text
                .as_bytes()
                .get(at + gap.len_utf8())
                .is_some_and(u8::is_ascii_digit)
        {
            at += gap.len_utf8();
            continue;
        }
        break;
    }
    if number_start == at || !text[number_start..at].bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let parsed = exact_decimal(&text[number_start..at], negative);
    let mut scale_word = None;
    let mut unit_kind = None;
    // Unit names such as `koz` take precedence over the single-letter scaling suffix `k`.
    let amount_unit = |at| {
        unit(text, at)
            .filter(|&(_, u)| u != UnitTok::Usd || currency_suffix(text, at).is_some())
            .or_else(|| {
                dimension(text, at)
                    .filter(|&(_, u)| u != UnitTok::Metre || currency.or(inherited).is_none())
            })
    };
    let suffix_start = spaces(text, at);
    if let Some((end, u)) = amount_unit(suffix_start) {
        unit_kind = Some(u);
        at = end;
    } else if let Some((end, s)) = scale(text, suffix_start) {
        scale_word = Some(s);
        at = end;
        if let Some((end, u)) = amount_unit(spaces(text, at)) {
            unit_kind = Some(u);
            at = end;
        }
    }
    // Preserve the existing USD unit marker independently of any prefix.
    // For example, C$125 million USD must retain both facts for basis checks.
    if unit_kind == Some(UnitTok::Usd) {
        currency = currency.or(Some(Currency::Usd));
    } else if unit_kind.is_none()
        && let Some((end, code)) = currency_suffix(text, spaces(text, at))
    {
        if currency.is_some_and(|prefix| prefix != code) {
            return Some(unsupported(text, start, end, "conflicting currency codes"));
        }
        currency = Some(code);
        at = end;
    }
    currency = currency.or(inherited);
    if unit_kind.is_none() {
        let suffix = spaces(text, at);
        for (p, usd, dollar) in [
            ("/oz", UnitTok::UsdPerOz, Some(UnitTok::DollarPerOz)),
            ("/lb", UnitTok::UsdPerLb, Some(UnitTok::DollarPerLb)),
            ("/tonne", UnitTok::UsdPerTonne, None),
        ] {
            if let Some(end) = phrase(text, suffix, p) {
                let matched = match currency {
                    Some(Currency::Usd) => Some(usd),
                    Some(Currency::Dollar) => dollar,
                    _ => None,
                };
                let Some(u) = matched else {
                    return Some(unsupported(text, start, end, "unsupported rate currency"));
                };
                unit_kind = Some(u);
                at = end;
                break;
            }
        }
    }
    if after_word(text, at) {
        while let Some(c) = text
            .get(at..)
            .and_then(|s| s.chars().next())
            .filter(|c| word(*c) || matches!(c, '.' | '+' | '-'))
        {
            at += c.len_utf8();
        }
        return Some(unsupported(
            text,
            start,
            at,
            "unsupported attached numeric notation",
        ));
    }
    if paren_negative {
        let end = spaces(text, at);
        if !text.get(end..).is_some_and(|s| s.starts_with(')')) {
            return Some(unsupported(
                text,
                start,
                at,
                "unclosed accounting parentheses",
            ));
        }
        at = end + 1;
        if explicit_sign {
            return Some(unsupported(
                text,
                start,
                at,
                "accounting parentheses with an explicit sign",
            ));
        }
    }
    let Some((mut value, mut step)) = parsed else {
        return Some(unsupported(
            text,
            start,
            at,
            "malformed or out-of-range exact decimal",
        ));
    };
    if let Some(s) = scale_word {
        let Some((v, d)) = scaled(value, s.power()).zip(scaled(step, s.power())) else {
            return Some(unsupported(
                text,
                start,
                at,
                "scaled decimal exceeds exact range",
            ));
        };
        value = v;
        step = d;
    }
    Some(Token::Number(NumberToken {
        span: (start, at),
        raw: text[start..at].to_string(),
        value,
        step,
        scale_word,
        currency,
        unit: unit_kind,
        percent: unit_kind == Some(UnitTok::Percent),
        paren_negative,
        hedge,
        range_with: None,
        range_step: None,
    }))
}

fn range_operand(text: &str, after_left: usize) -> Option<usize> {
    let next = spaces(text, after_left);
    let end = if let Some(end) = phrase(text, next, "to") {
        end
    } else {
        let c = text
            .get(next..)?
            .chars()
            .next()
            .filter(|c| matches!(c, '-' | '–' | '—'))?;
        next + c.len_utf8()
    };
    Some(spaces(text, end))
}

fn number(text: &str, at: usize) -> Option<Token> {
    let token = amount(text, at, None)?;
    let Some(right_start) = range_operand(text, token.span().1) else {
        return Some(token);
    };
    let inherited = match &token {
        Token::Number(n) => n.currency,
        _ => None,
    };
    let Some(endpoint) = amount(text, right_start, inherited) else {
        return Some(token);
    };
    let range_end = endpoint.span().1;
    let (Token::Number(mut left), Token::Number(right)) = (token, endpoint) else {
        return Some(unsupported(
            text,
            at,
            range_end,
            "unsupported range endpoint",
        ));
    };
    let currency = left.currency.or(right.currency);
    let unit = left.unit.or(right.unit);
    // Neither endpoint can relabel the other. Explicit rate denominators
    // retain their printed currency even when a prefix is inherited.
    let incompatible_currency = match (currency, unit) {
        (None, _) | (_, None) => false,
        (
            Some(c),
            Some(UnitTok::Usd | UnitTok::UsdPerOz | UnitTok::UsdPerLb | UnitTok::UsdPerTonne),
        ) => c != Currency::Usd,
        (Some(c), Some(UnitTok::DollarPerOz | UnitTok::DollarPerLb)) => c != Currency::Dollar,
        _ => true,
    };
    if left
        .currency
        .zip(right.currency)
        .is_some_and(|(a, b)| a != b)
        || left.unit.zip(right.unit).is_some_and(|(a, b)| a != b)
        || incompatible_currency
        || right.hedge.is_some()
    {
        return Some(unsupported(
            text,
            at,
            right.span.1,
            "incompatible range endpoints",
        ));
    }
    // A shared suffix can qualify a bare lower bound, never a printed unit.
    if left.unit.is_none()
        && left.scale_word.is_none()
        && let Some(s) = right.scale_word
    {
        let Some((v, d)) = scaled(left.value, s.power()).zip(scaled(left.step, s.power())) else {
            return Some(unsupported(
                text,
                at,
                right.span.1,
                "scaled range exceeds exact range",
            ));
        };
        left.value = v;
        left.step = d;
        left.scale_word = Some(s);
    }
    left.currency = currency;
    left.unit = unit;
    left.percent = left.unit == Some(UnitTok::Percent);
    left.range_with = Some(right.value);
    left.range_step = Some(right.step);
    left.span.1 = right.span.1;
    left.raw = text[at..right.span.1].to_string();
    Some(Token::Number(left))
}

/// Finite supported grammar only. Unrecognised prose is left untouched for the caller's supported-predicate
/// check. Period and basis metadata consume their own spans so they cannot become extra monetary amounts.
#[must_use]
pub fn tokenize(text: &str) -> Vec<Token> {
    let mut result = Vec::new();
    let mut at = 0;
    while let Some(c) = text.get(at..).and_then(|s| s.chars().next()) {
        if start_boundary(text, at) {
            let token = if let Some((end, kind)) = basis(text, at) {
                Some(Token::Basis {
                    span: (at, end),
                    kind,
                })
            } else if let Some((end, kind)) = period(text, at) {
                Some(Token::Period {
                    span: (at, end),
                    kind,
                })
            } else if matches!(c, '–' | '—') {
                amount(text, spaces(text, at + c.len_utf8()), None)
                    .map(|t| unsupported(text, at, t.span().1, "ambiguous standalone dash sign"))
            } else {
                number(text, at).or_else(|| {
                    unit(text, at).map(|(end, kind)| Token::Unit {
                        span: (at, end),
                        kind,
                    })
                })
            };
            if let Some(token) = token {
                at = token.span().1;
                result.push(token);
                continue;
            }
        }
        at += c.len_utf8();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(mantissa: i128, scale: u32) -> Dec {
        Dec { mantissa, scale }
    }
    fn one(text: &str) -> NumberToken {
        let tokens = tokenize(text);
        assert_eq!(tokens.len(), 1, "{text}: {tokens:?}");
        let Token::Number(number) = &tokens[0] else {
            panic!("expected number: {tokens:?}");
        };
        assert_eq!(&text[number.span.0..number.span.1], number.raw);
        number.clone()
    }

    #[test]
    fn printed_digits_define_exact_value_and_step() {
        for (text, value, step) in [
            ("1,637", dec(1637, 0), dec(1, 0)),
            ("1.64k", dec(1640, 0), dec(10, 0)),
            ("$1.6 thousand", dec(1600, 0), dec(100, 0)),
            ("190%", dec(190, 0), dec(1, 0)),
            ("1,640", dec(1640, 0), dec(1, 0)),
            ("1.60", dec(160, 2), dec(1, 2)),
            (".50", dec(50, 2), dec(1, 2)),
            ("2.50 million", dec(2500000, 0), dec(10000, 0)),
        ] {
            let number = one(text);
            assert_eq!(number.value, value, "{text}");
            assert_eq!(number.step, step, "{text}");
        }
        for text in ["US$1,637", "$1.637k", "1,637"] {
            let number = one(text);
            assert_eq!((number.value, number.step), (dec(1637, 0), dec(1, 0)));
        }
        assert!(one("190%").percent);
    }

    #[test]
    fn spaced_digit_groups_keep_exact_values_and_original_offsets() {
        for gap in ['\u{a0}', '\u{2009}', '\u{202f}'] {
            let printed = format!("US$1{gap}637.00/oz");
            let n = one(&format!("Δ {printed}."));
            assert_eq!(n.span, ("Δ ".len(), "Δ ".len() + printed.len()));
            assert_eq!(n.raw, printed);
            assert_eq!(n.unit, Some(UnitTok::UsdPerOz));
            assert_eq!((n.value, n.step), (dec(163700, 2), dec(1, 2)));
            let n = one(&format!("(2{gap}013{gap}009 CAD)"));
            assert_eq!(
                (n.value, n.currency),
                (dec(-2013009, 0), Some(Currency::Cad))
            );
            let n = one(&format!("1{gap}200–1{gap}500.0 tonnes"));
            assert_eq!((n.value, n.range_with), (dec(1200, 0), Some(dec(15000, 1))));
            assert_eq!(n.range_step, Some(dec(1, 1)));
            assert_eq!(n.unit, Some(UnitTok::Tonne));
            for bad in [
                format!("1{gap}23 koz"),
                format!("1{gap}234,000"),
                format!("1.2{gap}345"),
                format!("1{gap}000{gap}00"),
                format!("1{gap}200–1{gap}50 tonnes"),
            ] {
                assert!(
                    matches!(tokenize(&bad).as_slice(),
                    [Token::UnsupportedNumber { raw, .. }] if *raw == bad),
                    "{bad}"
                );
            }
            assert!(matches!(
                tokenize(&format!("Q1 2030{gap}100% basis")).as_slice(),
                [
                    Token::Period {
                        kind: PeriodTok::Quarter {
                            q: 1,
                            year: Some(2030)
                        },
                        ..
                    },
                    Token::Basis {
                        kind: BasisTok::Hundred,
                        ..
                    }
                ]
            ));
        }
        for gap in [" ", "\t", "\n"] {
            let tokens = tokenize(&format!("1{gap}637"));
            assert!(
                matches!(tokens.as_slice(), [Token::Number(a), Token::Number(b)]
                if a.raw == "1" && b.raw == "637")
            );
        }
        assert!(matches!(
            tokenize("1\u{a0}234\u{202f}567").as_slice(),
            [Token::UnsupportedNumber { .. }]
        ));
    }

    #[test]
    fn accounting_signs_units_and_currency_are_preserved() {
        let n = one("(708)");
        assert_eq!(n.value, dec(-708, 0));
        assert!(n.paren_negative);
        assert_eq!(one("−708").value, dec(-708, 0));
        assert_eq!(one("($708)").value, dec(-708, 0));
        assert_eq!(one("-US$708").currency, Some(Currency::Usd));
        let usd = one("US$1,637/oz");
        assert_eq!(usd.unit, Some(UnitTok::UsdPerOz));
        let unspecified = one("$1,637/oz");
        assert_eq!(unspecified.currency, Some(Currency::Dollar));
        assert_eq!(unspecified.unit, Some(UnitTok::DollarPerOz));
        assert_eq!(one("US$1.25/lb").unit, Some(UnitTok::UsdPerLb));
        assert_eq!(one("$1.25/lb").unit, Some(UnitTok::DollarPerLb));
        assert_eq!(one("C1 cash costs are US$1.25/lb").value, dec(125, 2));
        let n = one("1.6 koz");
        assert_eq!(
            (n.value, n.step, n.unit),
            (dec(16, 1), dec(1, 1), Some(UnitTok::Koz))
        );
        assert_eq!(n.scale_word, None, "a unit is not a scale-word conversion");
        assert_eq!(one("1.6 Moz").unit, Some(UnitTok::Moz));
        let pounds = one("12.50 Mlb");
        assert_eq!(
            (pounds.value, pounds.step, pounds.unit, pounds.scale_word),
            (dec(1250, 2), dec(1, 2), Some(UnitTok::Mlb), None)
        );
        let pounds = one("12.50 million pounds");
        assert_eq!(
            (pounds.value, pounds.step, pounds.unit, pounds.scale_word),
            (
                dec(12_500_000, 0),
                dec(10_000, 0),
                Some(UnitTok::Lb),
                Some(ScaleWord::Million)
            )
        );
        assert_eq!(one("€1.6 million").currency, Some(Currency::Eur));
        for text in ["2.50 g/t", "2.50g/t", "2.50 grams per tonne"] {
            let n = one(text);
            assert_eq!(
                (n.value, n.step, n.unit),
                (dec(250, 2), dec(1, 2), Some(UnitTok::GramsPerTonne))
            );
            assert!(!n.percent);
            assert_eq!(
                n.scale_word, None,
                "a grade unit does not rescale its value"
            );
        }
    }

    #[test]
    fn spatial_units_preserve_digits_and_source_spans_across_stages() {
        use UnitTok as U;
        for (suffix, unit) in [
            ("mm", U::Millimetre),
            ("cm", U::Centimetre),
            ("m", U::Metre),
            ("km", U::Kilometre),
            ("ha", U::Hectare),
            ("m²", U::SquareMetre),
            ("m2", U::SquareMetre),
            ("km²", U::SquareKilometre),
            ("km2", U::SquareKilometre),
            ("m³", U::CubicMetre),
            ("m3", U::CubicMetre),
        ] {
            for gap in ["", " ", "\u{202f}"] {
                let printed = format!("12.30{gap}{suffix}");
                let n = one(&format!("Δ {printed}."));
                assert_eq!(n.raw, printed);
                assert_eq!((n.value, n.step), (dec(1230, 2), dec(1, 2)));
                assert_eq!((n.unit, n.scale_word, n.currency), (Some(unit), None, None));
            }
        }
        let volume = one("1.20 million m³");
        assert_eq!(volume.unit, Some(U::CubicMetre));
        assert_eq!(
            (volume.value, volume.step),
            (dec(1_200_000, 0), dec(10_000, 0))
        );
        assert_eq!(one("12 months").raw, "12");
        assert!(matches!(
            tokenize("12mystery").as_slice(),
            [Token::UnsupportedNumber { .. }]
        ));
    }

    #[test]
    fn metres_are_distinct_from_millions_and_reporting_periods() {
        for text in ["12 m", "12m"] {
            let n = one(text);
            assert_eq!((n.value, n.unit), (dec(12, 0), Some(UnitTok::Metre)));
        }
        for text in [
            "12M",
            "US$12m",
            "C$12 m",
            "12m USD",
            "12m tonnes",
            "12 million",
        ] {
            let n = one(text);
            assert_eq!(n.value, dec(12_000_000, 0), "{text}");
            assert_eq!(n.scale_word, Some(ScaleWord::Million));
        }
        let band = one("1200–1500 m");
        assert_eq!(band.unit, Some(UnitTok::Metre));
        assert_eq!(
            (band.value, band.range_with),
            (dec(1200, 0), Some(dec(1500, 0)))
        );
        let distance = one("1.50 to 2.0 km");
        assert_eq!(distance.unit, Some(UnitTok::Kilometre));
        assert_eq!(
            (distance.step, distance.range_step),
            (dec(1, 2), Some(dec(1, 1)))
        );
        let capacity = one("500 m³ to 1 million m³");
        assert_eq!(capacity.value, dec(500, 0));
        assert_eq!(capacity.range_with, Some(dec(1_000_000, 0)));
        for text in ["12 m–15 km", "12 m to US$15", "12 m² to 15 m³"] {
            let tokens = tokenize(text);
            assert!(matches!(
                tokens.as_slice(),
                [Token::UnsupportedNumber { .. }]
            ));
            assert_eq!(tokens[0].span(), (0, text.len()));
        }
        let budget = one("US$1.50–2.0m");
        assert_eq!(budget.currency, Some(Currency::Usd));
        assert_eq!(
            (budget.value, budget.range_with),
            (dec(1_500_000, 0), Some(dec(2_000_000, 0)))
        );
    }

    #[test]
    fn currency_codes_bind_to_the_printed_amount_without_conversion() {
        for (code, currency) in [
            ("CAD", Currency::Cad),
            ("AUD", Currency::Aud),
            ("EUR", Currency::Eur),
            ("GBP", Currency::Gbp),
            ("USD", Currency::Usd),
        ] {
            for printed in [
                format!("{code} 1.250 million"),
                format!("1.250m\u{202f}{code}"),
                format!("1.250 million {code}"),
            ] {
                let n = one(&format!("Δ {printed}."));
                assert_eq!(n.raw, printed);
                assert_eq!(n.currency, Some(currency));
                assert_eq!((n.value, n.step), (dec(1_250_000, 0), dec(1_000, 0)));
            }
            let n = one(&format!("(1,250.00 {code})"));
            assert_eq!(n.currency, Some(currency));
            assert_eq!((n.value, n.step), (dec(-125000, 2), dec(1, 2)));
            let n = one(&format!("1.50–2.0m {code}"));
            assert_eq!(n.currency, Some(currency));
            assert_eq!(
                (n.value, n.range_with),
                (dec(1_500_000, 0), Some(dec(2_000_000, 0)))
            );
            assert_eq!(
                (n.step, n.range_step),
                (dec(10_000, 0), Some(dec(100_000, 0)))
            );
        }
        // Retain both markers so cited lint can still diagnose a conflicting basis.
        let conflict = one("C$125 million USD");
        assert_eq!(
            (conflict.currency, conflict.unit),
            (Some(Currency::Cad), Some(UnitTok::Usd))
        );
        assert_eq!(one("12 CADence").raw, "12");
        let tokens = tokenize("12 CAD 14");
        let [Token::Number(a), Token::Number(b)] = tokens.as_slice() else {
            panic!("expected two amounts: {tokens:?}");
        };
        assert_eq!((a.raw.as_str(), b.raw.as_str()), ("12", "CAD 14"));
    }

    #[test]
    fn written_quarters_and_metres_keep_their_own_spans() {
        for (ordinal, q) in [("First", 1), ("second", 2), ("third", 3), ("fourth", 4)] {
            for (suffix, year) in [("", None), (" of 2025", Some(2025))] {
                let label = format!("{ordinal}\u{a0}quarter{suffix}");
                let tokens = tokenize(&format!("{label}, 4.0 metres"));
                let [Token::Period { span, kind }, Token::Number(n)] = tokens.as_slice() else {
                    panic!("expected a quarter and a distance: {tokens:?}");
                };
                assert_eq!(*span, (0, label.len()));
                assert_eq!(*kind, PeriodTok::Quarter { q, year });
                assert_eq!(n.unit, Some(UnitTok::Metre));
                assert_eq!((n.value, n.step), (dec(40, 1), dec(1, 1)));
            }
        }
        for unit in ["meter", "meters", "metre", "metres"] {
            let n = one(&format!("1200–1500 {unit}"));
            assert_eq!(n.unit, Some(UnitTok::Metre));
            assert_eq!(n.range_with, Some(dec(1500, 0)));
        }
        assert!(tokenize("first quarterly report").is_empty());
        assert_eq!(one("12 metering stations").unit, None);
    }

    #[test]
    fn optional_period_year_cannot_consume_a_quantity() {
        for label in ["Q1", "first quarter", "H1", "second half", "nine months"] {
            for printed in [
                "1234.50",
                "1200–1500 tonnes",
                "1200 - 1500 tonnes",
                "1200 to 1500 tonnes",
                "1234 CAD",
                "1200 metres",
                "1100%",
            ] {
                let tokens = tokenize(&format!("{label} {printed}"));
                let [Token::Period { span, .. }, Token::Number(n)] = tokens.as_slice() else {
                    panic!("expected a period and {printed}: {tokens:?}");
                };
                assert_eq!(*span, (0, label.len()));
                assert_eq!(n.raw, printed);
            }
        }
        for printed in ["Q1 2026 — $15m", "Q1 2026 CAD 15", "Q1 2026, 15 tonnes"] {
            assert!(
                matches!(
                    tokenize(printed).first(),
                    Some(Token::Period {
                        span: (0, 7),
                        kind: PeriodTok::Quarter {
                            q: 1,
                            year: Some(2026)
                        }
                    })
                ),
                "{printed}"
            );
        }
    }

    #[test]
    fn a_following_price_cannot_rescale_a_measurement() {
        for price in [
            "CAD 14",
            "USD 14",
            "EUR .50",
            "GBP +14",
            "AUD −14",
            "€ 14",
            "$ 14",
        ] {
            let tokens = tokenize(&format!("12m {price}"));
            let [Token::Number(distance), Token::Number(amount)] = tokens.as_slice() else {
                panic!("expected a distance and a price: {tokens:?}");
            };
            assert_eq!(
                (distance.value, distance.unit),
                (dec(12, 0), Some(UnitTok::Metre)),
                "{price}"
            );
            assert_eq!(distance.raw, "12m");
            assert_eq!(amount.raw, price);
            assert!(amount.currency.is_some());
        }
    }

    #[test]
    fn explicit_amounts_do_not_disappear_into_year_ranges() {
        for printed in [
            "1200–1500 tonnes",
            "1200–1500.00",
            "1200–1500%",
            "1200–1500 thousand",
            "1200–1500 CAD",
            "1200–1500 USD/tonne",
            "1200–1500 km²",
        ] {
            let n = one(&format!("Δ {printed}."));
            assert_eq!(n.raw, printed);
            assert!(n.range_with.is_some(), "{printed}");
        }
        let n = one("1200–1500.00");
        assert_eq!(
            (n.range_with, n.range_step),
            (Some(dec(150000, 2)), Some(dec(1, 2)))
        );
        for printed in ["2024–2026.", "2024–26 budget", "2024–2026 CAD 25 million"] {
            assert!(
                matches!(
                    tokenize(printed).first(),
                    Some(Token::Period {
                        kind: PeriodTok::YearRange {
                            from: 2024,
                            to: 2026
                        },
                        ..
                    })
                ),
                "{printed}"
            );
        }
    }

    #[test]
    fn incompatible_endpoints_stay_visible_as_one_unsupported_range() {
        for printed in [
            "CAD 5–AUD 8",
            "5 CAD to 8 EUR",
            "5 USD–8 GBP",
            "US$5–8 CAD",
            "5 tonnes–8 koz",
            "5% to 8 CAD",
            "EUR 5–8 km",
            "5 m to 8 CAD",
            "5–8.2.3 tonnes",
            "5.2.3 tonnes to 8 tonnes",
            "5 CAD to 8 CAD/oz",
            "5 USD/oz–8/lb",
            "1200–1500/oz",
            "US$5–8 CAD/tonne",
            "CAD 5 EUR to 8 EUR",
            "5 CAD-8 AUD",
        ] {
            let tokens = tokenize(&format!("Δ {printed}."));
            let [Token::UnsupportedNumber { span, raw, .. }] = tokens.as_slice() else {
                panic!("expected one unsupported range for {printed}: {tokens:?}");
            };
            assert_eq!(*span, ("Δ ".len(), "Δ ".len() + printed.len()));
            assert_eq!(raw, printed);
        }
    }

    #[test]
    fn ranges_keep_both_endpoint_precisions() {
        let n = one("200 - 230");
        assert_eq!((n.value, n.range_with), (dec(200, 0), Some(dec(230, 0))));
        assert_eq!((n.step, n.range_step), (dec(1, 0), Some(dec(1, 0))));
        let n = one("3.40 to 3.75");
        assert_eq!((n.value, n.range_with), (dec(340, 2), Some(dec(375, 2))));
        assert_eq!((n.step, n.range_step), (dec(1, 2), Some(dec(1, 2))));
        let n = one("200–230 koz");
        assert_eq!(n.unit, Some(UnitTok::Koz));
        assert_eq!(n.range_with, Some(dec(230, 0)));
        let n = one("US$1.6–1.8 thousand/oz");
        assert_eq!((n.value, n.range_with), (dec(1600, 0), Some(dec(1800, 0))));
        assert_eq!(n.unit, Some(UnitTok::UsdPerOz));
    }

    #[test]
    fn hedges_are_qualifiers_without_an_invented_tolerance() {
        for (text, hedge) in [
            ("about 1.6 thousand", Hedge::About),
            ("close to 1.6 thousand", Hedge::CloseTo),
            ("approximately 1.6 thousand", Hedge::Approximately),
        ] {
            let n = one(text);
            assert_eq!(n.hedge, Some(hedge));
            assert_eq!((n.value, n.step), (dec(1600, 0), dec(100, 0)));
        }
        assert_eq!(one("about 1,640").step, dec(1, 0));
    }

    #[test]
    fn basis_words_are_lexical_and_never_default_ownership() {
        for (text, expected) in [
            ("equity share", BasisTok::Attributable),
            ("ATTRIBUTABLE", BasisTok::Attributable),
            ("100% basis", BasisTok::Hundred),
            ("100 % basis", BasisTok::Hundred),
            ("consolidated", BasisTok::Hundred),
            ("per ounce sold", BasisTok::PerOzSold),
            ("per oz produced", BasisTok::PerOzProduced),
            ("per pound sold", BasisTok::PerLbSold),
            ("per lb sold", BasisTok::PerLbSold),
            ("per pound produced", BasisTok::PerLbProduced),
            ("per lb produced", BasisTok::PerLbProduced),
            ("by-product", BasisTok::ByProduct),
            ("co-product", BasisTok::CoProduct),
            ("gold ounces", BasisTok::GoldOunces),
            ("gold equivalent", BasisTok::Geo),
            ("GEO", BasisTok::Geo),
            ("non-GAAP", BasisTok::NonGaap),
            ("API scorecard", BasisTok::Scorecard),
            ("compensation-adjusted", BasisTok::Scorecard),
            ("ownership basis unprinted", BasisTok::Unprinted),
            ("unprinted ownership", BasisTok::Unprinted),
        ] {
            assert_eq!(
                tokenize(text),
                vec![Token::Basis {
                    span: (0, text.len()),
                    kind: expected
                }]
            );
        }
        assert!(tokenize("unprinted geological attributablex").is_empty());
    }

    #[test]
    fn dated_periods_keep_absent_years_explicit_and_do_not_emit_amounts() {
        for (text, expected) in [
            (
                "Q2 2026",
                PeriodTok::Quarter {
                    q: 2,
                    year: Some(2026),
                },
            ),
            (
                "2026Q2",
                PeriodTok::Quarter {
                    q: 2,
                    year: Some(2026),
                },
            ),
            ("Q2", PeriodTok::Quarter { q: 2, year: None }),
            ("H1", PeriodTok::Half { h: 1, year: None }),
            ("first half", PeriodTok::Half { h: 1, year: None }),
            (
                "first half of 2026",
                PeriodTok::Half {
                    h: 1,
                    year: Some(2026),
                },
            ),
            (
                "2030H2",
                PeriodTok::Half {
                    h: 2,
                    year: Some(2030),
                },
            ),
            ("FY2025", PeriodTok::Fy { year: 2025 }),
            ("2025FY", PeriodTok::Fy { year: 2025 }),
            ("9M 2026", PeriodTok::NineMonths { year: Some(2026) }),
            ("9M2026", PeriodTok::NineMonths { year: Some(2026) }),
            ("20269M", PeriodTok::NineMonths { year: Some(2026) }),
            ("2026 9M", PeriodTok::NineMonths { year: Some(2026) }),
            (
                "nine months of 2026",
                PeriodTok::NineMonths { year: Some(2026) },
            ),
            (
                "first nine months 2026",
                PeriodTok::NineMonths { year: Some(2026) },
            ),
            ("nine months", PeriodTok::NineMonths { year: None }),
            (
                "2023–25",
                PeriodTok::YearRange {
                    from: 2023,
                    to: 2025,
                },
            ),
            ("three-year", PeriodTok::ThreeYear),
        ] {
            assert_eq!(
                tokenize(text),
                vec![Token::Period {
                    span: (0, text.len()),
                    kind: expected
                }]
            );
        }
    }

    #[test]
    fn nine_month_periods_preserve_numeric_millions_and_reject_word_prefixes() {
        for text in ["9M", "9m USD", "$9M", "9 million"] {
            let n = one(text);
            assert_eq!(n.value, dec(9_000_000, 0), "{text}");
            assert_eq!(n.scale_word, Some(ScaleWord::Million));
        }
        for text in ["$9M 2030 budget", "US$9M 2030 budget"] {
            let tokens = tokenize(text);
            let [Token::Number(amount), Token::Number(year)] = tokens.as_slice() else {
                panic!("currency-qualified amount cannot become a period: {tokens:?}");
            };
            assert_eq!(amount.value, dec(9_000_000, 0));
            assert_eq!(year.value, dec(2030, 0));
        }
        for text in [
            "9M20300",
            "9M2030x",
            "20309Mx",
            "20309Months",
            "nine monthsx",
        ] {
            assert!(
                !tokenize(text).iter().any(|t| matches!(
                    t,
                    Token::Period {
                        kind: PeriodTok::NineMonths { .. },
                        ..
                    }
                )),
                "{text}"
            );
        }
    }

    #[test]
    fn malformed_and_overflowing_numbers_stay_visible() {
        for text in [
            "1,23",
            "1,,000",
            "1.2.3",
            "1e3",
            "1e-3",
            "0xFF",
            "(-708)",
            "(708",
            "–708",
            "170141183460469231731687303715884105728",
            "0.000000000000000000000000000000000000001",
        ] {
            let tokens = tokenize(text);
            assert!(
                matches!(tokens.as_slice(), [Token::UnsupportedNumber { .. }]),
                "{text}: {tokens:?}"
            );
            assert_eq!(tokens[0].span(), (0, text.len()));
        }
        assert_eq!(
            one("170141183460469231731687303715884105727").value,
            dec(i128::MAX, 0)
        );
        assert_eq!(
            one("-170141183460469231731687303715884105728").value,
            dec(i128::MIN, 0)
        );
    }

    #[test]
    fn spans_are_original_bytes_and_claim_identifiers_are_not_amounts() {
        let text = "Écart: [US$1,637/oz](fmine:clm_1234abcd5678) in Q2 2026; 100% basis.";
        let tokens = tokenize(text);
        let numbers: Vec<_> = tokens
            .iter()
            .filter_map(|t| match t {
                Token::Number(n) => Some(n),
                _ => None,
            })
            .collect();
        assert_eq!(numbers.len(), 1);
        assert_eq!(numbers[0].raw, "US$1,637/oz");
        for token in tokens {
            let (start, end) = token.span();
            assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
            assert!(start < end && end <= text.len());
        }
        assert_eq!(
            tokenize("A draft has 7 unrelated numbers.")
                .iter()
                .filter(|t| matches!(t, Token::Number(_)))
                .count(),
            1
        );
    }

    #[test]
    fn arbitrary_utf8_is_total_and_spans_remain_valid() {
        use fmine_core::rand::{PhiloxStream, RngKey};
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 345,
            partition: 1,
            domain: 1,
            var_group: 1,
            realization: 0,
            brick: 0,
        });
        let alphabet = [
            'a', 'Q', 'H', 'F', 'Y', '0', '1', '2', '9', '.', ',', '-', '−', '–', '—', 'é', '界',
            '💎', '\n', '\u{a0}', '(', ')', '$', '€', '%', '/', ' ', 'k', '_',
        ];
        for _ in 0..500 {
            let text: String = (0..128)
                .map(|_| alphabet[(rng.next_u64() % alphabet.len() as u64) as usize])
                .collect();
            let mut prior_end = 0;
            for token in tokenize(&text) {
                let (start, end) = token.span();
                assert!(prior_end <= start && start < end && end <= text.len());
                assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
                if let Token::Number(n) = token {
                    assert_eq!(n.raw, text[start..end]);
                }
                prior_end = end;
            }
        }
    }
}
