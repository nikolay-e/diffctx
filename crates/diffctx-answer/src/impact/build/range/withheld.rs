//! A changed config is searched for what it says and prints only what it writes
//! as the name of something: every other term is a value, and a leak costs more
//! than a placeholder.

use std::cell::LazyCell;

use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

use diffctx_base::sanitize::{Redactions, sanitize};
use diffctx_facts::facts::config::{Dialect, Node, Options, Value, read};
use diffctx_graph::keytable::defined_names;
use diffctx_snapshot::snapshot::RunBudget;

use crate::run_provenance::state::ScoredState;

use super::super::super::callers::extension;
use super::super::super::keys::{changed::generated_names, read_budget, schema_keys};
use super::super::super::mentions::is_config_file;
use super::super::super::output::{KeySearch, PathReference, REDACTED, StaleReference};
use super::super::super::removed::{noted_or_default, read_or_note};

/// The keys whose scalar declares a name a reader spells back (`- alert: DemoDown`).
const DECLARING: &[&str] = &["name", "id", "alert", "record", "job_name", "operationId"];

/// A collection whose keys may be the secrets themselves.
static KEYED_BY_SECRETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(token|password|secret|credential|(api|private|access|secret)[_.-]?key)s?$")
        .expect("a constant pattern is valid")
});

/// The kinds of a typed reader's term, `route /v1/orders/{}`.
const TYPED: &[&str] = &[
    "env", "image", "route", "table", "column", "proto", "metric",
];

static BRACED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{[^{}/]*\}").expect("a constant pattern is valid"));

/// CDATA, a closing tag, an opening tag with its attributes and `/`, or text.
static XML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"<!--[\s\S]*?-->|<!\[CDATA\[([\s\S]*?)\]\]>|<[?!][^>]*>|</([\w.:-]+)\s*>|",
        r#"<([\w.:-]+)((?:\s+[\w.:-]+\s*=\s*(?:"[^"]*"|'[^']*'))*)\s*(/?)>|([^<]+)"#,
    ))
    .expect("a constant pattern is valid")
});

static ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([\w.:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("a constant pattern is valid")
});

/// The name an INI-like line writes. A line with no delimiter is a directive and
/// its value (`requirepass VAL`), and base64 padding ends a line in `=` too.
fn ini_name<'t>(key: &'t str, value: &Node) -> Option<&'t str> {
    let mut words = key
        .strip_prefix("export ")
        .unwrap_or(key)
        .split_whitespace();
    let head = words.next()?;
    let proved = match &value.value {
        Value::Map(_) => return Some(key),
        Value::Scalar(scalar) => !scalar.text.is_empty() && !scalar.text.starts_with('='),
        _ => words.next().is_some(),
    };
    proved.then_some(head)
}

/// What one config file writes, at the base and the head together.
#[derive(Default)]
struct Written {
    names: FxHashSet<String>,
    /// Each value with the key path it sits under.
    values: Vec<(String, String)>,
}

impl Written {
    fn read(&mut self, path: &str, text: &str, budget: &RunBudget) {
        let dialect = match extension(path).as_str() {
            "xml" | "xsd" | "wsdl" => {
                self.xml(text);
                let generated = text.lines().flat_map(|line| generated_names(path, line));
                self.names.extend(generated);
                return;
            }
            "yaml" | "yml" => Dialect::Yaml,
            "json" => Dialect::Json,
            "toml" => Dialect::Toml,
            _ => Dialect::Ini,
        };
        let ini = dialect == Dialect::Ini;
        // A backslash joins the next line to the value, which the reader does not know.
        let joined = if ini {
            text.replace("\\\r\n", "").replace("\\\n", "")
        } else {
            text.to_string()
        };
        let reading = read(dialect, joined.as_bytes(), Options::default(), budget);
        if reading.is_whole() {
            for document in &reading.documents {
                self.walk(document, "", "", ini);
            }
            self.names.extend(defined_names(path, text));
        }
    }

    fn walk(&mut self, node: &Node, path: &str, collection: &str, ini: bool) {
        match &node.value {
            Value::Map(entries) => {
                for entry in entries {
                    let key = entry.key.text.as_str();
                    let name = if ini {
                        ini_name(key, &entry.value)
                    } else {
                        // A map written as a key (`{{ .Values.x }}`) names nothing.
                        Some(key).filter(|key| !key.starts_with(['{', '[']))
                    };
                    let held = (!ini || KEYED_BY_SECRETS.is_match(collection)).then_some(key);
                    let (inside, name) = self.enter(path, collection, name, held);
                    match &entry.value.value {
                        Value::Scalar(scalar) => self.scalar(&scalar.text, &inside, name),
                        _ => self.walk(&entry.value, &inside, name, ini),
                    }
                }
            }
            Value::Seq(items) => {
                for item in items {
                    self.walk(item, path, "", ini);
                }
            }
            Value::Scalar(scalar) => self.scalar(&scalar.text, path, ""),
            Value::Null => {}
        }
    }

    fn xml(&mut self, text: &str) {
        let mut open: Vec<(String, &str)> = Vec::new();
        for token in XML.captures_iter(text) {
            let (path, element) = open
                .last()
                .map_or(("", ""), |(path, element)| (path.as_str(), *element));
            if let Some(tag) = token.get(3).map(|tag| tag.as_str()) {
                let (inside, _) = self.enter(path, element, Some(tag), Some(tag));
                for attribute in ATTRIBUTE.captures_iter(&token[4]) {
                    let key = attribute.get(1).map_or("", |key| key.as_str());
                    let (at, name) = self.enter(&inside, tag, Some(key), Some(key));
                    let value = attribute.get(2).or_else(|| attribute.get(3));
                    self.scalar(value.map_or("", |value| value.as_str()), &at, name);
                }
                if token[5].is_empty() {
                    open.push((inside, tag));
                }
            } else if token.get(2).is_some() {
                open.pop();
            } else if let Some(body) = token.get(1).or_else(|| token.get(6)) {
                self.scalar(body.as_str().trim(), path, element);
            }
        }
    }

    /// The path of what a key holds, and the name it holds it by. A key not
    /// proved a name, or one its collection may be keyed by as a secret, is
    /// `*` in the path and `held` as a value.
    fn enter<'k>(
        &mut self,
        path: &str,
        collection: &str,
        name: Option<&'k str>,
        held: Option<&str>,
    ) -> (String, &'k str) {
        let below = |segment: &str| {
            format!("{path}.{segment}")
                .trim_start_matches('.')
                .to_string()
        };
        if let Some(name) = name.filter(|_| !KEYED_BY_SECRETS.is_match(collection)) {
            self.names.insert(name.to_string());
            self.names
                .extend(name.split(['.', ':']).map(str::to_string));
            self.names
                .insert(BRACED.replace_all(name, "{}").into_owned());
            return (below(name), name);
        }
        self.values
            .extend(held.map(|key| (key.to_string(), path.to_string())));
        (below("*"), "")
    }

    /// The whole scalar under a declaring key is a name, any other a value.
    fn scalar(&mut self, text: &str, path: &str, key: &str) {
        let key = key.rsplit(':').next().unwrap_or(key);
        if DECLARING.iter().any(|d| d.eq_ignore_ascii_case(key)) {
            self.names.insert(text.to_string());
        } else if !text.is_empty() {
            self.values.push((text.to_string(), path.to_string()));
        }
    }

    /// The key path `term` sits under as a value, or inside one.
    fn place(&self, term: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(value, _)| value == term)
            .or_else(|| self.values.iter().find(|(value, _)| value.contains(term)))
            .map(|(_, path)| path.as_str())
            .filter(|path| !path.is_empty())
    }
}

fn shape_of(text: &str) -> Option<&'static str> {
    sanitize(text).1.categories.first().copied()
}

/// The shape of a known secret `term` has or is a piece of. `sides` pairs each
/// searched file's text with its sanitized form: a term gone from the second is
/// a piece of a secret.
fn shaped(term: &str, sides: &[(String, String)]) -> Option<&'static str> {
    shape_of(term).or_else(|| {
        let (text, _) = sides
            .iter()
            .find(|(text, clean)| text.contains(term) && !clean.contains(term))?;
        let chunk = text.split_whitespace().find(|chunk| chunk.contains(term));
        // Only a key block spans chunks that match no shape on their own.
        Some(chunk.and_then(shape_of).unwrap_or("private_key"))
    })
}

pub(super) fn withhold(
    state: &ScoredState,
    named_by: &mut [PathReference],
    searches: &mut [KeySearch],
    stale: &mut Vec<StaleReference>,
) -> Option<Redactions> {
    // Each term with the changed file it was read from.
    let terms: Vec<(&str, &str)> = searches
        .iter()
        .flat_map(|s| {
            let path = s.path.as_str();
            let keys = s.keys.iter().map(move |k| (path, k.as_str()));
            let apart = s.kept_apart.iter();
            keys.chain(apart.filter_map(|r| Some((r.target.as_str(), r.key.as_deref()?))))
        })
        .chain(
            named_by
                .iter()
                .filter_map(|r| Some((r.target.as_str(), r.key.as_deref()?))),
        )
        .chain(
            stale
                .iter()
                .filter_map(|r| Some((r.target.as_str(), r.kind.strip_prefix("removed ")?))),
        )
        .collect();
    if terms.is_empty() {
        return None;
    }
    let paths: FxHashSet<&str> = terms.iter().map(|&(path, _)| path).collect();

    let source = state.run.source();
    let budget = read_budget(state);
    let tree = LazyCell::new(|| read_or_note(state, source.list_paths(&state.root_dir)));
    let mut sides: Vec<(String, String)> = Vec::new();
    let mut configs: FxHashMap<String, Written> = FxHashMap::default();
    for path in paths {
        let file = state.root_dir.join(path);
        let was = state
            .renamed_files
            .iter()
            .find(|(_, new)| new == path)
            .map_or_else(|| file.clone(), |(old, _)| state.root_dir.join(old));
        let head = source.read_to_string(&file);
        let base = noted_or_default(state, source.base().read_lossy(&was).map_err(Into::into));
        if is_config_file(path) {
            let written = configs.entry(path.to_string()).or_default();
            for text in [&head, &base].into_iter().flatten() {
                written.read(path, text, &budget);
            }
            // A record the change adds is searched by its siblings' keys too.
            if base.is_none() {
                written.names.extend(schema_keys(state, path, &tree));
            }
        }
        for text in [head, base].into_iter().flatten() {
            let clean = sanitize(&text).0;
            sides.push((text, clean));
        }
    }
    let mut redactions = Redactions::default();
    let mut withheld: FxHashMap<String, String> = FxHashMap::default();
    for (path, term) in terms {
        if withheld.contains_key(term) {
            continue;
        }
        let key = term
            .split_once(' ')
            .filter(|(kind, _)| TYPED.contains(kind))
            .map_or(term, |(_, key)| key);
        let written = configs.get(path);
        // A name in one place that is a value in another is hidden.
        let is_value = written.is_some_and(|w| {
            !w.names.contains(key)
                || configs
                    .values()
                    .any(|other| other.values.iter().any(|(value, _)| value == key))
        });
        let Some(why) = shaped(term, &sides).or_else(|| is_value.then_some("config_value")) else {
            continue;
        };
        let at = written
            .filter(|_| why == "config_value")
            .and_then(|w| w.place(key));
        let placeholder = at.map_or_else(
            || format!("{REDACTED}{why}]"),
            |at| format!("{REDACTED}value of {at}]"),
        );
        redactions.merge(Redactions {
            count: 1,
            categories: vec![why],
        });
        withheld.insert(term.to_string(), placeholder);
    }

    let replace = |key: &mut String| {
        if let Some(placeholder) = withheld.get(key.as_str()) {
            key.clone_from(placeholder);
        }
    };
    for search in searches {
        search.keys.iter_mut().for_each(replace);
        for row in &mut search.kept_apart {
            row.key.iter_mut().for_each(replace);
        }
        let mut seen = FxHashSet::default();
        search
            .kept_apart
            .retain(|r| seen.insert((r.path.clone(), r.line, r.key.clone())));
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
