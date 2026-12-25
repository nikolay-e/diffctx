//! A table by its schema, a column by its table: the migration that adds, renames or drops
//! `customers.display_name` and the entity field mapped onto it.

use regex::Regex;
use std::sync::LazyLock;

use super::extract::{
    CodeLang, FileClass, Kind, Lines, RawRecord, Role, Strength, first_group, pattern, raw_record,
};
use diffctx_base::canon::canon_key;

/// Words the SQL patterns can capture that are no table.
const NOT_A_TABLE: &[&str] = &[
    "select",
    "from",
    "where",
    "set",
    "values",
    "table",
    "dual",
    "information_schema",
    "pg_catalog",
    "public",
    "the",
    "this",
    "that",
    "into",
    "update",
    "delete",
    "insert",
    "join",
    "null",
    "true",
    "false",
    "with",
    "only",
    "exists",
    "not",
    "temp",
    "temporary",
    "unlogged",
    "index",
    "view",
    "schema",
    "lateral",
    "unnest",
    "generate_series",
    "json_each",
    "each",
];

/// Schemas a database searches without being told: a table behind one is
/// the bare name.
const DEFAULT_SCHEMAS: &[&str] = &["public", "dbo", "main"];
/// Schemas the database keeps for itself.
const SYSTEM_SCHEMAS: &[&str] = &[
    "information_schema",
    "pg_catalog",
    "sys",
    "mysql",
    "performance_schema",
];

fn sql_word(w: &str) -> bool {
    w.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A table's key: its name behind its schema when it has one, so `stems.assets`
/// is not `library.assets`. `file_schema` is the one a file states for the
/// names it spells bare.
pub(super) fn table_record(
    raw: &str,
    role: Role,
    mechanism: &'static str,
    line: usize,
    file_schema: Option<&str>,
) -> Option<RawRecord> {
    let cleaned = raw
        .chars()
        .filter(|c| !matches!(c, '"' | '`' | '\'' | '[' | ']'))
        .collect::<String>()
        .to_ascii_lowercase();
    let (schema, name) = match cleaned.split_once('.') {
        Some((schema, name)) => (Some(schema), name),
        None => (file_schema, cleaned.as_str()),
    };
    if name.len() < 3 || !sql_word(name) || NOT_A_TABLE.contains(&name) {
        return None;
    }
    let key = match schema {
        Some(s) if SYSTEM_SCHEMAS.contains(&s) || !sql_word(s) => return None,
        Some(s) if !DEFAULT_SCHEMAS.contains(&s) => format!("{s}.{name}"),
        _ => name.to_string(),
    };
    Some(raw_record(
        Kind::Table,
        key,
        Strength::Strong,
        role,
        mechanism,
        line,
    ))
}

pub(super) const TABLE_PATH: &str = r#"([`"\[]?\w+[`"\]]?\.[`"\[]?\w+[`"\]]?|[`"\[]?\w+)"#;

static SQL_STATEMENT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&format!(
        r"(?i)\b(?:create|alter)\s+table\s+(?:if\s+(?:not\s+)?exists\s+)?(?:only\s+)?{TABLE_PATH}([^;]*)"
    ))
});
static SQL_COLUMN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?im)(?:^|[(,]|\sto\s)\s*(?:(?:add|drop|alter|modify|change|rename)\s+(?:column\s+)?(?:if\s+(?:not\s+)?exists\s+)?)?["`\[]?([a-z_]\w*)"#,
    )
});
/// What stands where a column may and names none.
const NOT_A_COLUMN: &str = " add alter change check column constraint drop exclude foreign index key modify primary rename unique ";
static XML_TAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"<\w+\s[^>]*>"));
static XML_TABLE: LazyLock<Regex> = LazyLock::new(|| pattern(r#"\stableName\s*=\s*"(\w+)""#));
static XML_COLUMN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r#"^<column\s(?:[^>]*\s)?name\s*=\s*"(\w+)"|\s(?:c|oldC|newC)olumnName\s*=\s*"(\w+)""#)
});
static ENTITY: LazyLock<Regex> = LazyLock::new(|| pattern(r"@Entity\b(?s:.*?)\bclass\s+(\w+)"));
static ENTITY_TABLE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"@Table\([^)]*?\bname\s*=\s*"(\w+)""#));
/// A field behind its annotations: Java's by its modifier, Kotlin's by `val`.
static FIELD: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:@[\w:.]+(?:\((?:[^()]|\([^()]*\))*\))?\s+)*(?:(?:private|protected)\s+(?:[\w.]+(?:<[^;=]*>)?(?:\[\])?\s+)+(\w+)\s*[;=]|(?:\w+\s+)*va[lr]\s+(\w+)\s*:)",
    )
});
static FIELD_COLUMN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"@(?:\w+:)?(?:Join)?Column\([^)]*?\bname\s*=\s*"(\w+)""#));
/// A field the default naming gives no column of its own name.
static NO_COLUMN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"@(?:\w+:)?(?:Transient|\w+To(?:One|Many)|Embedded|Element)|\sstatic\s")
});

/// One unit writes one table under one name: the schema, which an entity
/// rarely spells, is left out of the key, and columns meet inside a unit.
fn column(
    table: &str,
    name: &str,
    role: Role,
    mechanism: &'static str,
    (line, end): (usize, usize),
) -> Option<RawRecord> {
    let name = canon_key(name);
    let table = table_record(table, role, mechanism, line, None)?;
    let bare = table.key.rsplit('.').next()?;
    (!NOT_A_COLUMN.contains(&format!(" {name} "))).then(|| RawRecord {
        kind: Kind::Column,
        key: format!("{bare}.{name}"),
        end,
        ..table
    })
}

pub(super) fn columns(class: FileClass, text: &str, lines: &Lines, out: &mut Vec<RawRecord>) {
    let written = |table, name: &str, at, mechanism| {
        column(
            table,
            name,
            Role::Set,
            mechanism,
            (lines.of(at), lines.of(at)),
        )
    };
    match class {
        FileClass::Sql => {
            for statement in SQL_STATEMENT.captures_iter(text) {
                let (Some(table), Some(body)) = (statement.get(1), statement.get(2)) else {
                    continue;
                };
                for (name, at) in SQL_COLUMN
                    .captures_iter(body.as_str())
                    .filter_map(|c| first_group(&c))
                {
                    out.extend(written(
                        table.as_str(),
                        name,
                        body.start() + at,
                        "sql-column",
                    ));
                }
            }
        }
        FileClass::Xml => {
            let mut table = "";
            for tag in XML_TAG.find_iter(text) {
                if let Some(named) = XML_TABLE.captures(tag.as_str()).and_then(|c| c.get(1)) {
                    table = named.as_str();
                }
                for (name, at) in XML_COLUMN
                    .captures_iter(tag.as_str())
                    .filter_map(|c| first_group(&c))
                {
                    out.extend(written(table, name, tag.start() + at, "liquibase-column"));
                }
            }
        }
        FileClass::Code(CodeLang::Jvm) => {
            let mut entities = ENTITY.captures_iter(text).peekable();
            let mut from = 0;
            while let Some(entity) = entities.next() {
                let (Some(all), Some(class)) = (entity.get(0), entity.get(1)) else {
                    continue;
                };
                let table = ENTITY_TABLE
                    .captures_iter(&text[from..all.end()])
                    .last()
                    .and_then(|c| c.get(1))
                    .map_or_else(|| canon_key(class.as_str()), |m| m.as_str().to_string());
                from = all.end();
                let to = entities
                    .peek()
                    .and_then(|e| e.get(0))
                    .map_or(text.len(), |e| e.start());
                for field in FIELD.captures_iter(&text[from..to]) {
                    let Some((name, at)) = first_group(&field) else {
                        continue;
                    };
                    let spelled = FIELD_COLUMN.captures(&field[0]).and_then(|c| c.get(1));
                    if spelled.is_none() && NO_COLUMN.is_match(&field[0]) {
                        continue;
                    }
                    let start = field.get(0).map_or(0, |m| m.start());
                    let line = lines.of(from + spelled.map_or(at, |m| start + m.start()));
                    let name = spelled.map_or(name, |m| m.as_str());
                    out.extend(column(
                        &table,
                        name,
                        Role::Read,
                        "jpa-field",
                        (line, lines.of(from + at)),
                    ));
                }
            }
        }
        _ => {}
    }
}
