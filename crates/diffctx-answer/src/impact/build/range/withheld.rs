//! A changed secret value is searched as text and never printed.

use once_cell::sync::Lazy;
use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};

use diffctx_base::sanitize::{Redactions, sanitize};

use crate::run_provenance::state::ScoredState;

use super::super::super::mentions::is_config_file;
use super::super::super::output::{KeySearch, PathReference, REDACTED, StaleReference, WITHHELD};
use super::super::super::removed::noted_or_default;

/// How a name of a secret ends, lowercased and without `_`, `-` and `.`.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    // Takes a working directory (`PWD`) with it: a leak costs more than a withheld path.
    "pwd",
    "secret",
    "token",
    "credential",
    "credentials",
    "apikey",
    "privatekey",
    "secretkey",
    "accesskey",
];

static ASSIGNMENT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"["']?([\w.$-]+)["']?[ \t]*(?::=|=>|[:=])"#).expect("a constant pattern is valid")
});

static ELEMENT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"<([\w.:-]+)(?:\s[^<>]*)?>([^<]*)").expect("a constant pattern is valid")
});

static URL_PASSWORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"://[^\s/:@"']*:([^\s/"']+)@"#).expect("a constant pattern is valid")
});

/// A secret value this long is not to be printed inside a longer term either.
const PIECE: usize = 8;

fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '_' | '-' | '.'))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn names_a_secret(name: &str) -> bool {
    let name = plain(name);
    SECRET_NAMES.iter().any(|end| name.ends_with(end))
}

fn quoted(rest: &str) -> Option<&str> {
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let inner = &rest[1..];
    let mut escaped = false;
    let end = inner.find(|c| {
        let closes = c == quote && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    });
    Some(&inner[..end.unwrap_or(inner.len())])
}

fn scalar(rest: &str) -> &str {
    quoted(rest).unwrap_or_else(|| rest.split([',', ' ', '}']).next().unwrap_or(rest))
}

fn is_reference(value: &str) -> bool {
    (value.starts_with("${") || value.starts_with("{{")) && !value.contains(":-")
}

/// What a key at `column` holds: the rest of its line, and the deeper lines
/// below when the line only opens a block.
fn value_of<'t>(rest: &'t str, column: usize, below: &[&'t str]) -> Vec<&'t str> {
    let value = quoted(rest).unwrap_or(rest);
    if is_reference(value) {
        return Vec::new();
    }
    let mut held = vec![value];
    if rest.is_empty() || rest.starts_with(['|', '>', '&', '!', '{', '[', '#']) {
        let block = below
            .iter()
            .filter(|line| !line.trim().is_empty())
            .take_while(|line| line.len() - line.trim_start().len() > column);
        for line in block {
            let value = match line.trim().split_once(": ") {
                Some((key, _)) if plain(key).ends_with("secretname") => continue,
                Some((_, value)) => value,
                None => line.trim(),
            };
            if !is_reference(value.trim_start_matches(['"', '\''])) {
                held.push(value);
            }
        }
    }
    held
}

/// The slices of a config text that sit under a secret-named key (a Kubernetes
/// `name:` and `value:` pair included) or a `Secret`'s data, or are the
/// password of a URL.
fn secret_values(text: &str) -> Vec<&str> {
    // A manifest may hold several documents, and `data:` may precede `kind:`.
    text.split("\n---").flat_map(document_secrets).collect()
}

fn document_secrets(document: &str) -> Vec<&str> {
    let lines: Vec<&str> = document.lines().collect();
    let secret = lines.iter().any(|line| {
        ASSIGNMENT.captures(line).is_some_and(|found| {
            found.get(0).is_some_and(|whole| {
                &found[1] == "kind" && scalar(line[whole.end()..].trim()) == "Secret"
            })
        })
    });
    let mut held = Vec::new();
    let mut entry: Option<(usize, usize)> = None;
    for (row, &line) in lines.iter().enumerate() {
        for found in ASSIGNMENT.captures_iter(line) {
            let (Some(whole), Some(name)) = (found.get(0), found.get(1)) else {
                continue;
            };
            let rest = line[whole.end()..].trim();
            let column = name.start();
            let of_entry = name.as_str() == "value"
                && entry.is_some_and(|(at, under)| at == row || under == column);
            if matches!(name.as_str(), "name" | "key") {
                entry = names_a_secret(scalar(rest)).then_some((row, column));
            }
            let of_secret = secret && matches!(name.as_str(), "data" | "stringData");
            if of_entry || of_secret || names_a_secret(name.as_str()) {
                held.extend(value_of(rest, column, &lines[row + 1..]));
            }
        }
        held.extend(
            ELEMENT
                .captures_iter(line)
                .filter(|element| names_a_secret(&element[1]))
                .filter_map(|element| element.get(2))
                .map(|body| body.as_str()),
        );
        held.extend(
            URL_PASSWORD
                .captures_iter(line)
                .filter_map(|url| url.get(1))
                .map(|password| password.as_str())
                .filter(|password| !is_reference(password)),
        );
    }
    held
}

/// What a config text writes as the name of something, never as its value.
fn key_names(text: &str) -> impl Iterator<Item = &str> {
    text.lines().flat_map(|line| {
        let assigned = ASSIGNMENT.captures_iter(line).filter_map(move |found| {
            let (whole, name) = (found.get(0)?, found.get(1)?);
            let before = line[..whole.start()].trim_end();
            let rest = &line[whole.end()..];
            let separates = if whole.as_str().ends_with(':') {
                line[name.end()..].starts_with(['"', '\''])
                    || rest.is_empty()
                    || rest.starts_with(char::is_whitespace)
            } else {
                // Base64 padding ends in `=` too.
                !rest.is_empty() && !rest.starts_with('=')
            };
            (separates && !before.ends_with([':', '='])).then_some(name)
        });
        assigned
            .chain(ELEMENT.captures_iter(line).filter_map(|e| e.get(1)))
            .map(|name| name.as_str())
            .flat_map(|name| std::iter::once(name).chain(name.split('.')))
    })
}

fn shape_of(text: &str) -> Option<&'static str> {
    sanitize(text).1.categories.first().copied()
}

/// Why `term` may not be printed. `sides` pairs each searched file's text with
/// its sanitized form: a term gone from the second is a piece of a secret.
fn category(term: &str, sides: &[(String, String)], values: &[&str]) -> Option<&'static str> {
    shape_of(term)
        .or_else(|| {
            let (text, _) = sides
                .iter()
                .find(|(text, clean)| text.contains(term) && !clean.contains(term))?;
            let chunk = text.split_whitespace().find(|chunk| chunk.contains(term));
            // Only a key block spans chunks that match no shape on their own.
            Some(chunk.and_then(shape_of).unwrap_or("private_key"))
        })
        .or_else(|| {
            let held = values
                .iter()
                .any(|v| v.contains(term) || (v.len() >= PIECE && term.contains(v)));
            (held || !secret_values(term).is_empty()).then_some("secret_value")
        })
}

pub(super) fn withhold(
    state: &ScoredState,
    named_by: &mut [PathReference],
    searches: &mut [KeySearch],
    stale: &mut Vec<StaleReference>,
) -> Option<Redactions> {
    let kept_apart = searches.iter().flat_map(|s| &s.kept_apart);
    let terms: FxHashSet<&str> = searches
        .iter()
        .flat_map(|s| s.keys.iter().map(String::as_str))
        .chain(
            named_by
                .iter()
                .chain(kept_apart)
                .filter_map(|r| r.key.as_deref()),
        )
        .chain(stale.iter().filter_map(|r| r.kind.strip_prefix("removed ")))
        .collect();
    if terms.is_empty() {
        return None;
    }
    let paths: FxHashSet<&str> = searches
        .iter()
        .map(|s| s.path.as_str())
        .chain(
            named_by
                .iter()
                .filter(|r| r.key.is_some())
                .map(|r| r.target.as_str()),
        )
        .collect();

    let mut sides: Vec<(String, String)> = Vec::new();
    let mut configs: Vec<usize> = Vec::new();
    for path in paths {
        let source = state.run.source();
        let file = state.root_dir.join(path);
        let was = state
            .renamed_files
            .iter()
            .find(|(_, new)| new == path)
            .map_or_else(|| file.clone(), |(old, _)| state.root_dir.join(old));
        let head = source.read_to_string(&file);
        let base = noted_or_default(state, source.base().read_lossy(&was).map_err(Into::into));
        for text in [head, base].into_iter().flatten() {
            let clean = sanitize(&text).0;
            if is_config_file(path) {
                configs.push(sides.len());
            }
            sides.push((text, clean));
        }
    }
    let values: Vec<&str> = configs
        .iter()
        .flat_map(|&at| secret_values(&sides[at].0))
        .collect();
    let mut redactions = Redactions::default();
    let withheld: FxHashMap<String, String> = terms
        .into_iter()
        .filter_map(|term| {
            let why = category(term, &sides, &values)?;
            redactions.merge(Redactions {
                count: 1,
                categories: vec![why],
            });
            Some((term.to_string(), format!("{REDACTED}{why}]")))
        })
        .collect();

    let replace = |key: &mut String| {
        if let Some(placeholder) = withheld.get(key.as_str()) {
            key.clone_from(placeholder);
        }
    };
    let names: FxHashSet<&str> = configs
        .iter()
        .flat_map(|&at| key_names(&sides[at].0))
        .collect();
    for search in searches {
        search.keys.iter_mut().for_each(replace);
        for row in &mut search.kept_apart {
            row.key.iter_mut().for_each(replace);
        }
        let mut seen = FxHashSet::default();
        search
            .kept_apart
            .retain(|r| seen.insert((r.path.clone(), r.line, r.key.clone())));
        // A value no line outside the diff spells tells the reader nothing but itself.
        if search.named == 0 && search.kept_apart.is_empty() && is_config_file(&search.path) {
            for key in &mut search.keys {
                if !key.starts_with(REDACTED) && !names.contains(key.as_str()) {
                    *key = WITHHELD.to_string();
                }
            }
        }
    }
    for row in named_by {
        row.key.iter_mut().for_each(replace);
    }
    for row in stale.iter_mut() {
        if let Some(placeholder) = row
            .kind
            .strip_prefix("removed ")
            .and_then(|key| withheld.get(key))
        {
            row.kind = format!("removed {placeholder}");
        }
    }
    let mut seen = FxHashSet::default();
    stale.retain(|r| seen.insert((r.path.clone(), r.line, r.target.clone(), r.kind.clone())));
    (!redactions.is_empty()).then_some(redactions)
}
