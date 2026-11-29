//! Schema-validated loader for `franken_accounting/registries/books.toml`
//! (plan §21.3.2, `ADR-ERP-MIRROR-01`, `bd-l7mc.1`).
//!
//! Determinism: Exact

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::Path;

use crate::RegistryError;
use crate::toml_subset::{TomlField, TomlRow, TomlValue, parse_subset};

/// Relative path from the workspace root to the FA books registry.
pub const BOOKS_REGISTRY_REL_PATH: &str = "franken_accounting/registries/books.toml";

/// Expected `schema_version` for `books.toml`.
pub const BOOKS_SCHEMA_VERSION: i64 = 1;

const REGISTRY_NAME: &str = "books.toml";

/// Fixed accounting posture of an FA book for its lifetime (`ADR-ERP-MIRROR-01`, §21.3.2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LedgerOfRecord {
    /// FA is FrankenMining's sole book of record; the bridge posts reviewed summaries directly.
    Fa,
    /// An external ERP (`erp:<system>`) stays the statutory ledger; the ERP mirror is the sole
    /// trunk channel in FA, and bridge-originated FM trunk posts are refused (rule I3).
    Erp(String),
}

impl LedgerOfRecord {
    /// Parses a `ledger_of_record` string: `"fa"` or `"erp:[a-z0-9_-]+"`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.is_empty() {
            return Err("ledger_of_record must not be empty".to_string());
        }
        if raw == "fa" {
            return Ok(Self::Fa);
        }
        if let Some(system) = raw.strip_prefix("erp:") {
            if !system.is_empty()
                && system
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                return Ok(Self::Erp(system.to_string()));
            }
            return Err(format!(
                "invalid ERP system in ledger_of_record '{raw}'; expected 'erp:[a-z0-9_-]+'"
            ));
        }
        Err(format!(
            "unknown ledger_of_record mode '{raw}'; expected 'fa' or 'erp:[a-z0-9_-]+'"
        ))
    }

    /// Returns `true` when this book is in `erp:<system>` mode.
    #[must_use]
    pub const fn is_erp(&self) -> bool {
        matches!(self, Self::Erp(_))
    }

    /// Coarse uniqueness tag (`"fa"` vs `"erp"`) for enforcing at most one book per
    /// `(site, legal_entity, mode)`.
    #[must_use]
    pub const fn mode_tag(&self) -> &'static str {
        match self {
            Self::Fa => "fa",
            Self::Erp(_) => "erp",
        }
    }
}

impl fmt::Display for LedgerOfRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fa => f.write_str("fa"),
            Self::Erp(system) => write!(f, "erp:{system}"),
        }
    }
}

/// One validated `[[book]]` row in `franken_accounting/registries/books.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookRow {
    pub book_id: String,
    pub site: String,
    pub legal_entity: String,
    pub ledger_of_record: LedgerOfRecord,
}

/// Validated contents of `franken_accounting/registries/books.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BooksRegistry {
    pub schema_version: i64,
    pub books: Vec<BookRow>,
}

impl BooksRegistry {
    /// Loads and validates `<workspace_root>/franken_accounting/registries/books.toml`.
    pub fn load_from_root(workspace_root: &Path) -> Result<Self, RegistryError> {
        let path = workspace_root.join(BOOKS_REGISTRY_REL_PATH);
        let text = fs::read_to_string(&path).map_err(|e| RegistryError::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        Self::parse(&text)
    }

    /// Parses and validates `books.toml` text using the strict TOML subset parser.
    pub fn parse(toml_text: &str) -> Result<Self, RegistryError> {
        let doc = parse_subset(toml_text).map_err(|e| RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!("TOML subset violation: {e}"),
        })?;

        let mut schema_version: Option<i64> = None;
        for field in &doc.top {
            match field.key.as_str() {
                "schema_version" => match field.value {
                    TomlValue::Int(v) if v == BOOKS_SCHEMA_VERSION => schema_version = Some(v),
                    TomlValue::Int(v) => {
                        return Err(RegistryError::SchemaViolation {
                            registry: REGISTRY_NAME.to_string(),
                            detail: format!(
                                "line {}: unsupported schema_version {v} (expected {BOOKS_SCHEMA_VERSION})",
                                field.line
                            ),
                        });
                    }
                    TomlValue::Str(_) => {
                        return Err(RegistryError::SchemaViolation {
                            registry: REGISTRY_NAME.to_string(),
                            detail: format!(
                                "line {}: schema_version must be integer {BOOKS_SCHEMA_VERSION}",
                                field.line
                            ),
                        });
                    }
                },
                other => {
                    return Err(RegistryError::SchemaViolation {
                        registry: REGISTRY_NAME.to_string(),
                        detail: format!("line {}: unknown top-level key '{other}'", field.line),
                    });
                }
            }
        }
        let Some(schema_version) = schema_version else {
            return Err(RegistryError::SchemaViolation {
                registry: REGISTRY_NAME.to_string(),
                detail: "missing required top-level key 'schema_version = 1'".to_string(),
            });
        };

        let mut books = Vec::new();
        let mut seen_ids = BTreeSet::new();
        let mut seen_site_entity_mode = BTreeSet::new();

        for row in &doc.rows {
            if row.table != "book" {
                return Err(RegistryError::SchemaViolation {
                    registry: REGISTRY_NAME.to_string(),
                    detail: format!(
                        "line {}: unexpected table '[[{}]]' (only '[[book]]' is allowed)",
                        row.line, row.table
                    ),
                });
            }
            let parsed = parse_book_row(row)?;
            if !seen_ids.insert(parsed.book_id.clone()) {
                return Err(RegistryError::DuplicateId {
                    registry: REGISTRY_NAME.to_string(),
                    id: parsed.book_id,
                });
            }
            let mode_key = (
                parsed.site.clone(),
                parsed.legal_entity.clone(),
                parsed.ledger_of_record.mode_tag(),
            );
            if !seen_site_entity_mode.insert(mode_key) {
                return Err(RegistryError::SchemaViolation {
                    registry: REGISTRY_NAME.to_string(),
                    detail: format!(
                        "line {}: (site='{}', legal_entity='{}') maps to more than one '{}' book",
                        row.line,
                        parsed.site,
                        parsed.legal_entity,
                        parsed.ledger_of_record.mode_tag()
                    ),
                });
            }
            books.push(parsed);
        }

        if books.is_empty() {
            return Err(RegistryError::SchemaViolation {
                registry: REGISTRY_NAME.to_string(),
                detail: "registry must declare at least one [[book]] row".to_string(),
            });
        }

        Ok(Self {
            schema_version,
            books,
        })
    }

    /// Looks up a validated book row by `book_id`.
    #[must_use]
    pub fn get(&self, book_id: &str) -> Option<&BookRow> {
        self.books.iter().find(|b| b.book_id == book_id)
    }

    /// Number of books in `ledger_of_record = "fa"` mode.
    #[must_use]
    pub fn fa_count(&self) -> usize {
        self.books
            .iter()
            .filter(|b| !b.ledger_of_record.is_erp())
            .count()
    }

    /// Number of books in `ledger_of_record = "erp:<system>"` mode.
    #[must_use]
    pub fn erp_count(&self) -> usize {
        self.books
            .iter()
            .filter(|b| b.ledger_of_record.is_erp())
            .count()
    }

    /// Canonical structured registry check log line (`bd-l7mc.1`).
    #[must_use]
    pub fn log_line(&self) -> String {
        format!(
            "{{\"registry\":\"books.toml\",\"rows\":{},\"fa\":{},\"erp\":{}}}",
            self.books.len(),
            self.fa_count(),
            self.erp_count()
        )
    }
}

fn parse_book_row(row: &TomlRow) -> Result<BookRow, RegistryError> {
    for field in &row.fields {
        if !matches!(
            field.key.as_str(),
            "book_id" | "site" | "legal_entity" | "ledger_of_record"
        ) {
            return Err(RegistryError::SchemaViolation {
                registry: REGISTRY_NAME.to_string(),
                detail: format!(
                    "line {}: unknown field '{}' in [[book]] row",
                    field.line, field.key
                ),
            });
        }
    }

    let book_id = required_nonempty_str(row, "book_id")?;
    if book_id.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!(
                "line {}: book_id '{book_id}' must not contain whitespace",
                row.line
            ),
        });
    }
    let site = required_nonempty_str(row, "site")?;
    let legal_entity = required_nonempty_str(row, "legal_entity")?;
    let mode_field = row
        .get("ledger_of_record")
        .ok_or_else(|| RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!(
                "line {}: missing required field 'ledger_of_record'",
                row.line
            ),
        })?;
    let mode_raw = expect_str(mode_field)?;
    let ledger_of_record =
        LedgerOfRecord::parse(mode_raw).map_err(|detail| RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!("line {}: {detail}", mode_field.line),
        })?;

    Ok(BookRow {
        book_id: book_id.to_string(),
        site: site.to_string(),
        legal_entity: legal_entity.to_string(),
        ledger_of_record,
    })
}

fn required_nonempty_str<'a>(row: &'a TomlRow, key: &str) -> Result<&'a str, RegistryError> {
    let field = row.get(key).ok_or_else(|| RegistryError::SchemaViolation {
        registry: REGISTRY_NAME.to_string(),
        detail: format!("line {}: missing required field '{key}'", row.line),
    })?;
    let s = expect_str(field)?;
    if s.trim().is_empty() {
        return Err(RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!("line {}: field '{key}' must not be empty", field.line),
        });
    }
    Ok(s)
}

fn expect_str(field: &TomlField) -> Result<&str, RegistryError> {
    match &field.value {
        TomlValue::Str(s) => Ok(s.as_str()),
        TomlValue::Int(_) => Err(RegistryError::SchemaViolation {
            registry: REGISTRY_NAME.to_string(),
            detail: format!(
                "line {}: field '{}' must be a string",
                field.line, field.key
            ),
        }),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn test_books_registry_rejects_unknown_mode() {
        let bad = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-1"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "sap"
"#;
        let err = BooksRegistry::parse(bad).expect_err("unknown mode must be refused");
        assert!(
            matches!(err, RegistryError::SchemaViolation { ref registry, .. } if registry == "books.toml"),
            "unexpected error: {err:?}"
        );

        let bad_upper = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-2"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:SAP"
"#;
        assert!(
            BooksRegistry::parse(bad_upper).is_err(),
            "uppercase ERP system must be refused"
        );

        let bad_empty_sys = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-3"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:"
"#;
        assert!(
            BooksRegistry::parse(bad_empty_sys).is_err(),
            "empty ERP system after 'erp:' must be refused"
        );
    }

    #[test]
    fn test_books_registry_rejects_duplicate_book_id() {
        let dup = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-DUP"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:sap"

[[book]]
book_id = "BK-SYN-DUP"
site = "SYN2"
legal_entity = "SYN2"
ledger_of_record = "fa"
"#;
        let err = BooksRegistry::parse(dup).expect_err("duplicate book_id must be refused");
        assert_eq!(
            err,
            RegistryError::DuplicateId {
                registry: "books.toml".to_string(),
                id: "BK-SYN-DUP".to_string(),
            }
        );
    }

    #[test]
    fn test_books_registry_rejects_empty_mode() {
        let empty = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-EMPTY"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = ""
"#;
        let err = BooksRegistry::parse(empty).expect_err("empty ledger_of_record must be refused");
        assert!(
            matches!(err, RegistryError::SchemaViolation { ref detail, .. } if detail.contains("must not be empty")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn test_books_registry_rejects_duplicate_site_entity_per_mode() {
        let dup_mode = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-A"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:sap"

[[book]]
book_id = "BK-SYN-B"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:oracle"
"#;
        let err = BooksRegistry::parse(dup_mode)
            .expect_err("two erp books for same (site, legal_entity) must be refused");
        assert!(
            matches!(err, RegistryError::SchemaViolation { ref detail, .. } if detail.contains("more than one 'erp' book")),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn test_books_registry_allows_one_fa_and_one_erp_for_same_site_entity() {
        let ok = r#"
schema_version = 1

[[book]]
book_id = "BK-SYN-ERP"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "erp:sap_s4-01"

[[book]]
book_id = "BK-SYN-FA"
site = "SYN"
legal_entity = "SYN1"
ledger_of_record = "fa"
"#;
        let reg = BooksRegistry::parse(ok).expect("distinct modes per (site, legal_entity) pass");
        assert_eq!(reg.books.len(), 2);
        assert_eq!(reg.fa_count(), 1);
        assert_eq!(reg.erp_count(), 1);
        assert_eq!(
            reg.log_line(),
            "{\"registry\":\"books.toml\",\"rows\":2,\"fa\":1,\"erp\":1}"
        );
    }
}
