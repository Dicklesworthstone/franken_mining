//! Cell number formats (bd-jg43.1): the `numFmts` and `cellXfs` of a workbook's styles part, and each cell's
//! format resolved from its `s` attribute by ECMA-376 Part 1 (§18.3.1.4 `c`, §18.8.30 `numFmt`).
//!
//! Resolution never guesses. A cell without `s` uses xf 0. An `s` past the end of `cellXfs` is
//! [`NumberFormat::BadStyleIndex`], and a `numFmtId` that is neither listed in `numFmts` nor built in is
//! [`NumberFormat::Unknown`]; neither is clamped or defaulted to General. A workbook with no styles part formats
//! every cell as built-in 0 (General).

use std::collections::{BTreeMap, BTreeSet};

use crate::IoError;
use crate::xlsx::{
    extract_attr_exact, iter_xml_start_tags, parser_view, workbook_attributes, xml_element_close,
};

/// The built-in formats ECMA-376 Part 1 §18.8.30 defines, by `numFmtId`. Ids 5–8, 23–36 and 41–44 are
/// locale-dependent and not defined there; a workbook that uses them must list them in `numFmts`.
pub const BUILTIN_FORMATS: [(u32, &str); 28] = [
    (0, "General"),
    (1, "0"),
    (2, "0.00"),
    (3, "#,##0"),
    (4, "#,##0.00"),
    (9, "0%"),
    (10, "0.00%"),
    (11, "0.00E+00"),
    (12, "# ?/?"),
    (13, "# ??/??"),
    (14, "mm-dd-yy"),
    (15, "d-mmm-yy"),
    (16, "d-mmm"),
    (17, "mmm-yy"),
    (18, "h:mm AM/PM"),
    (19, "h:mm:ss AM/PM"),
    (20, "h:mm"),
    (21, "h:mm:ss"),
    (22, "m/d/yy h:mm"),
    (37, "#,##0 ;(#,##0)"),
    (38, "#,##0 ;[Red](#,##0)"),
    (39, "#,##0.00;(#,##0.00)"),
    (40, "#,##0.00;[Red](#,##0.00)"),
    (45, "mm:ss"),
    (46, "[h]:mm:ss"),
    (47, "mmss.0"),
    (48, "##0.0E+0"),
    (49, "@"),
];

/// The built-in format code for `id`, if ECMA-376 defines one.
#[must_use]
pub fn builtin_code(id: u32) -> Option<&'static str> {
    BUILTIN_FORMATS
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, code)| *code)
}

/// A cell's number format as resolved from its style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumberFormat {
    /// A built-in id from [`BUILTIN_FORMATS`] that the workbook does not redefine.
    Builtin(u32),
    /// Built-in General in the inspected layout that fits short decimals (bd-272.3).
    GeneralWithRoom,
    /// A format listed in the workbook's `numFmts`, with its code decoded from XML.
    Custom { id: u32, code: String },
    /// A `numFmtId` neither listed nor built in.
    Unknown(u32),
    /// An `s` attribute past the end of `cellXfs`.
    BadStyleIndex(u32),
}

impl NumberFormat {
    /// The format code, or a description naming the id or index that resolves to none. This is the key of
    /// `Workbook::format_census` and of `scripts/oracle/formats.py`.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            Self::Builtin(id) => builtin_code(*id)
                .map_or_else(|| format!("unknown numFmtId {id}"), ToString::to_string),
            Self::GeneralWithRoom => "General".to_string(),
            Self::Custom { code, .. } => code.clone(),
            Self::Unknown(id) => format!("unknown numFmtId {id}"),
            Self::BadStyleIndex(s) => format!("bad style index {s}"),
        }
    }
}

/// A workbook's styles part, reduced to what number formats need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Styles {
    /// `numFmts`: id to format code (entities decoded).
    pub num_fmts: BTreeMap<u32, String>,
    /// `cellXfs`, in order: each xf's `numFmtId` (absent means 0).
    pub cell_xf_num_fmt: Vec<u32>,
    short_general_styles: BTreeSet<u32>,
}

impl Styles {
    pub(crate) fn supports_short_general(&self, style: Option<u32>) -> bool {
        style.is_some_and(|id| self.short_general_styles.contains(&id))
    }

    pub(crate) fn has_short_general_styles(&self) -> bool {
        !self.short_general_styles.is_empty()
    }

    /// The number format of a cell whose `s` attribute is `style` (absent: xf 0).
    #[must_use]
    pub fn format_of(&self, style: Option<u32>) -> NumberFormat {
        let s = style.unwrap_or(0);
        let Some(&id) = usize::try_from(s)
            .ok()
            .and_then(|i| self.cell_xf_num_fmt.get(i))
        else {
            return NumberFormat::BadStyleIndex(s);
        };
        if let Some(code) = self.num_fmts.get(&id) {
            NumberFormat::Custom {
                id,
                code: code.clone(),
            }
        } else if builtin_code(id).is_some() {
            NumberFormat::Builtin(id)
        } else {
            NumberFormat::Unknown(id)
        }
    }
}

/// The body of the single style list with this name. An omitted or self-closing list has no entries.
fn section<'a>(xml: &'a str, name: &'a str) -> Result<Option<&'a str>, IoError> {
    let tags = iter_xml_start_tags(xml, name);
    let open = match tags.as_slice() {
        [] => return Ok(None),
        [open] => *open,
        _ => return Err(IoError::Xml(format!("styles: duplicate {name} list"))),
    };
    if open.ends_with("/>") {
        return Ok(None);
    }
    // `open` is a slice of `xml`, so its address difference is its byte offset.
    let start = open.as_ptr() as usize - xml.as_ptr() as usize + open.len();
    let (body, _) = xml_element_close(&xml[start..], &format!("</{name}"))
        .ok_or_else(|| IoError::Xml(format!("styles: missing closing tag for {name}")))?;
    Ok(Some(body))
}

fn id_attr(tag: &str, name: &str) -> Result<Option<u32>, IoError> {
    extract_attr_exact(tag, name)
        .map(|v| {
            v.trim().parse::<u32>().map_err(|_| {
                IoError::Xml(format!("styles: {name} {v:?} is not an unsigned integer"))
            })
        })
        .transpose()
}

/// Parses a styles part: every `<numFmt>` of `<numFmts>` and the `numFmtId` of every `<xf>` of `<cellXfs>`, in
/// order. `<cellStyleXfs>` is consulted only for the Normal font used in column width units. A `numFmt`
/// without a valid id or a code, or an `xf` whose `numFmtId`
/// is not an unsigned integer, is an error. Duplicate list names, duplicate custom format ids, unclosed lists,
/// and markup the scanner does not read (`xlsx::parser_view`) are also errors.
pub fn parse_styles(xml: &str) -> Result<Styles, IoError> {
    parse_styles_with_theme(xml, None)
}

pub(crate) fn parse_styles_with_theme(xml: &str, theme: Option<&str>) -> Result<Styles, IoError> {
    let xml = parser_view("styles part", xml)?;
    let xml = xml.as_ref();
    let mut styles = Styles::default();
    if let Some(body) = section(xml, "numFmts")? {
        for tag in iter_xml_start_tags(body, "numFmt") {
            let id = id_attr(tag, "numFmtId")?
                .ok_or_else(|| IoError::Xml("styles: numFmt without numFmtId".to_string()))?;
            let code = extract_attr_exact(tag, "formatCode")
                .ok_or_else(|| IoError::Xml(format!("styles: numFmt {id} without formatCode")))?;
            if styles.num_fmts.insert(id, code).is_some() {
                return Err(IoError::Xml(format!("styles: duplicate numFmtId {id}")));
            }
        }
    }
    if let Some(body) = section(xml, "cellXfs")? {
        let tags = iter_xml_start_tags(body, "xf");
        for tag in &tags {
            styles
                .cell_xf_num_fmt
                .push(id_attr(tag, "numFmtId")?.unwrap_or(0));
        }
        if !styles.num_fmts.contains_key(&0) {
            styles.short_general_styles =
                short_general_styles(xml, theme, body, &tags).unwrap_or_default();
        }
    }
    Ok(styles)
}

/// DESIGN (bd-272.3): the bounded layout uses Calibri 11 for column width units and plain
/// Arial 8 for the displayed digits. A theme override must agree with the declared Normal font.
fn short_general_styles(
    xml: &str,
    theme: Option<&str>,
    cell_xfs_body: &str,
    cell_xfs: &[&str],
) -> Option<BTreeSet<u32>> {
    let fonts = section(xml, "fonts").ok()??;
    let font_tags = iter_xml_start_tags(fonts, "font");
    let normal_styles = section(xml, "cellStyles").ok()??;
    let mut normal = iter_xml_start_tags(normal_styles, "cellStyle")
        .into_iter()
        .filter(|tag| extract_attr_exact(tag, "builtinId").as_deref() == Some("0"));
    let normal_id: usize = extract_attr_exact(normal.next()?, "xfId")?.parse().ok()?;
    if normal.next().is_some() {
        return None;
    }
    let style_xfs = section(xml, "cellStyleXfs").ok()??;
    let normal_xf = *iter_xml_start_tags(style_xfs, "xf").get(normal_id)?;
    let normal_font_id: usize = extract_attr_exact(normal_xf, "fontId")?.parse().ok()?;
    let normal_font = element_body(fonts, font_tags.get(normal_font_id)?, "font")?;
    if !plain_font(normal_font, "Calibri", "11") {
        return None;
    }
    match iter_xml_start_tags(normal_font, "scheme").as_slice() {
        [] => {}
        [tag] if extract_attr_exact(tag, "val").as_deref() == Some("minor") => {
            let theme = parser_view("theme part", theme?).ok()?;
            let minor = section(&theme, "a:minorFont").ok()??;
            if !tag_value(minor, "a:latin", "typeface", "Calibri") {
                return None;
            }
        }
        _ => return None,
    }

    let arial8: BTreeSet<_> = font_tags
        .iter()
        .enumerate()
        .filter(|&(_, tag)| {
            element_body(fonts, tag, "font").is_some_and(|font| {
                plain_font(font, "Arial", "8") && iter_xml_start_tags(font, "scheme").is_empty()
            })
        })
        .map(|(index, _)| index)
        .collect();
    Some(
        cell_xfs
            .iter()
            .enumerate()
            .filter_map(|(i, tag)| {
                let attrs = workbook_attributes(tag, "cell format").ok()?;
                let font: usize = attrs.get("fontId")?.parse().ok()?;
                if attrs.get("numFmtId")? != "0"
                    || attrs.get("applyFont")? != "1"
                    || attrs.get("applyAlignment")? != "1"
                    || !arial8.contains(&font)
                {
                    return None;
                }
                let xf = element_body(cell_xfs_body, tag, "xf")?;
                let alignments = iter_xml_start_tags(xf, "alignment");
                let [alignment] = alignments.as_slice() else {
                    return None;
                };
                let attrs = workbook_attributes(alignment, "cell alignment").ok()?;
                if attrs.len() != 3
                    || attrs.get("horizontal")? != "center"
                    || attrs.get("vertical")? != "center"
                    || attrs.get("wrapText")? != "1"
                {
                    return None;
                }
                u32::try_from(i).ok()
            })
            .collect(),
    )
}

fn element_body<'a>(xml: &'a str, tag: &str, name: &str) -> Option<&'a str> {
    if tag.ends_with("/>") {
        return None;
    }
    let start = tag.as_ptr() as usize - xml.as_ptr() as usize + tag.len();
    xml_element_close(&xml[start..], &format!("</{name}")).map(|(body, _)| body)
}

fn plain_font(xml: &str, name: &str, size: &str) -> bool {
    tag_value(xml, "name", "val", name)
        && tag_value(xml, "sz", "val", size)
        && ["b", "i", "condense", "extend", "vertAlign"]
            .iter()
            .all(|tag| iter_xml_start_tags(xml, tag).is_empty())
}

fn tag_value(xml: &str, tag: &str, attribute: &str, expected: &str) -> bool {
    let tags = iter_xml_start_tags(xml, tag);
    matches!(tags.as_slice(), [start]
        if workbook_attributes(start, tag).is_ok_and(|attrs| attrs.get(attribute).is_some_and(|value| value == expected)))
}

/// The resolved styles part named by a single internal workbook relationship.
#[must_use]
pub fn styles_part_name(rels_xml: &str) -> Option<String> {
    crate::xlsx::metadata_part_name(rels_xml, "styles")
        .ok()
        .flatten()
}

/// Whether a stored decimal (optional sign, digits with an optional point, optional exponent) is not an integer,
/// decided exactly on the text. `None` for text that is not such a decimal.
#[must_use]
pub fn decimal_is_non_integer(text: &str) -> Option<bool> {
    let t = text.trim();
    let t = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mantissa, exponent) = match t.find(['e', 'E']) {
        Some(i) => {
            let e = &t[i + 1..];
            let digits = e.strip_prefix(['+', '-']).unwrap_or(e);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (
                &t[..i],
                e.parse::<i64>().unwrap_or(if e.starts_with('-') {
                    i64::MIN / 2
                } else {
                    i64::MAX / 2
                }),
            )
        }
        None => (t, 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if (int_part.is_empty() && frac_part.is_empty())
        || !int_part
            .bytes()
            .chain(frac_part.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    // The digits int_part ++ frac_part, with the point after int_part, moved `exponent` places right.
    let point = i64::try_from(int_part.len())
        .unwrap_or(i64::MAX)
        .saturating_add(exponent);
    let first_fractional = usize::try_from(point.max(0)).unwrap_or(usize::MAX);
    Some(
        int_part
            .bytes()
            .chain(frac_part.bytes())
            .skip(first_fractional)
            .any(|b| b != b'0'),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLES: &str = r#"<?xml version="1.0"?><styleSheet xmlns="x"><numFmts count="2"><numFmt numFmtId="164" formatCode="_(* #,##0_);_(* \(#,##0\);_(* &quot;-&quot;??_);_(@_)"/><numFmt numFmtId="3" formatCode="0.0"/></numFmts><cellStyleXfs count="1"><xf numFmtId="49"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0"/><xf fontId="1" numFmtId="164" applyNumberFormat="1"/><xf fontId="2"/><xf numFmtId="200"/></cellXfs></styleSheet>"#;

    #[test]
    fn test_parse_styles_numfmts_and_cellxfs() {
        let s = parse_styles(STYLES).expect("styles");
        assert_eq!(s.num_fmts.len(), 2);
        assert_eq!(
            s.cell_xf_num_fmt,
            [0, 164, 0, 200],
            "cellStyleXfs is not read"
        );
        assert_eq!(s.format_of(Some(0)), NumberFormat::Builtin(0));
        assert_eq!(s.format_of(Some(0)).code(), "General");
        assert_eq!(
            s.format_of(Some(1)),
            NumberFormat::Custom {
                id: 164,
                code: "_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"??_);_(@_)".to_string()
            }
        );
        // An xf without numFmtId is format 0.
        assert_eq!(s.format_of(Some(2)), NumberFormat::Builtin(0));
    }

    #[test]
    fn test_format_code_entities_decoded() {
        let s = parse_styles(STYLES).expect("styles");
        assert_eq!(
            s.num_fmts[&164],
            "_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"??_);_(@_)"
        );
        // A listed id below 164 is the workbook's own code, not the built-in one.
        assert_eq!(s.num_fmts[&3], "0.0", "listed ids win over built-ins");
        let redefined = Styles {
            num_fmts: BTreeMap::from([(3, "0.0".to_string())]),
            cell_xf_num_fmt: vec![3],
            ..Styles::default()
        };
        assert_eq!(redefined.format_of(None).code(), "0.0");
    }

    #[test]
    fn test_cell_without_s_uses_xf0() {
        let s = Styles {
            num_fmts: BTreeMap::new(),
            cell_xf_num_fmt: vec![2, 3],
            ..Styles::default()
        };
        assert_eq!(s.format_of(None), NumberFormat::Builtin(2));
        assert_eq!(s.format_of(None).code(), "0.00");
    }

    #[test]
    fn test_bad_style_index_is_not_clamped() {
        let s = parse_styles(STYLES).expect("styles");
        assert_eq!(s.format_of(Some(4)), NumberFormat::BadStyleIndex(4));
        assert_eq!(s.format_of(Some(4)).code(), "bad style index 4");
        // No cellXfs at all: even xf 0 is out of range.
        assert_eq!(
            Styles::default().format_of(None),
            NumberFormat::BadStyleIndex(0)
        );
    }

    #[test]
    fn test_unknown_numfmt_id_is_unknown() {
        let s = parse_styles(STYLES).expect("styles");
        assert_eq!(s.format_of(Some(3)), NumberFormat::Unknown(200));
        assert_eq!(s.format_of(Some(3)).code(), "unknown numFmtId 200");
        // A locale-dependent built-in id (5) that the workbook does not list is unknown too.
        let five = Styles {
            num_fmts: BTreeMap::new(),
            cell_xf_num_fmt: vec![5],
            ..Styles::default()
        };
        assert_eq!(five.format_of(None), NumberFormat::Unknown(5));
    }

    #[test]
    fn test_parse_styles_refuses_bad_ids() {
        for bad in [
            r#"<styleSheet><numFmts><numFmt formatCode="0"/></numFmts></styleSheet>"#,
            r#"<styleSheet><numFmts><numFmt numFmtId="164"/></numFmts></styleSheet>"#,
            r#"<styleSheet><cellXfs><xf numFmtId="-1"/></cellXfs></styleSheet>"#,
        ] {
            assert!(parse_styles(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn test_styles_part_name() {
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
        assert_eq!(styles_part_name(rels).as_deref(), Some("xl/styles.xml"));
        let absolute = rels.replace("Target=\"styles.xml\"", "Target=\"/xl/theme/styles2.xml\"");
        assert_eq!(
            styles_part_name(&absolute).as_deref(),
            Some("xl/theme/styles2.xml")
        );
        assert_eq!(styles_part_name("<Relationships/>"), None);
    }

    #[test]
    fn test_decimal_is_non_integer_exact() {
        for (text, want) in [
            ("0", Some(false)),
            ("2026", Some(false)),
            ("-37.899642999999998", Some(true)),
            ("12.000", Some(false)),
            ("1.25E+2", Some(false)),
            ("1.255E+2", Some(true)),
            ("1.2E+1", Some(false)),
            ("1.23E+1", Some(true)),
            ("1E-3", Some(true)),
            ("5e0", Some(false)),
            (".5", Some(true)),
            ("3.", Some(false)),
            ("+7", Some(false)),
            ("1e-400", Some(true)),
            ("", None),
            ("1.2.3", None),
            ("1e", None),
            ("inf", None),
        ] {
            assert_eq!(decimal_is_non_integer(text), want, "{text:?}");
        }
    }
}
