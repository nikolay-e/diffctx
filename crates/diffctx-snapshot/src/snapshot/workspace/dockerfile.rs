//! A `Dockerfile`'s `ENV PYTHONPATH`: the directories of the repository the
//! image puts on the import path, read through the `COPY` that places them.

use super::{Draft, Files, Result, dir_of, join, name_of};

pub(super) fn python_path(files: &Files, draft: &mut Draft) -> Result<()> {
    let dockerfiles: Vec<&str> = files.all().filter(|p| is_dockerfile(name_of(p))).collect();
    for path in dockerfiles {
        let Some(text) = files.read(path)? else {
            continue;
        };
        let stages = stages(&text);
        let mut entries: Vec<&String> = stages.iter().flat_map(|s| &s.python_path).collect();
        if entries.is_empty() {
            continue;
        }
        entries.sort();
        entries.dedup();
        let context = [dir_of(path), ""];
        let mut dirs = vec![dir_of(path).to_string()];
        for entry in entries {
            let holding = || stages.iter().filter(|s| s.python_path.contains(entry));
            let found: Vec<String> = holding()
                .flat_map(|stage| stage.repository_dirs(files, &context, entry))
                .collect();
            if found.is_empty() && !holding().any(|stage| stage.is_foreign(entry)) {
                draft.lose(
                    path,
                    format!("PYTHONPATH names /{entry}, which no COPY places from the repository"),
                );
            }
            dirs.extend(found);
        }
        dirs.sort();
        dirs.dedup();
        draft.mutual(dirs);
    }
    Ok(())
}

fn is_dockerfile(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == "dockerfile" || name.starts_with("dockerfile.") || name.ends_with(".dockerfile")
}

/// Stages that copy the whole of one another multiply what each holds: a copy past
/// this many is not followed, and an entry only it places is lost.
const MAX_COPIES: usize = 1024;

/// What a build stage holds at its end; a stage built `FROM` it starts there.
#[derive(Default, Clone)]
struct Stage {
    /// The name `AS` gives it, in lower case.
    name: Option<String>,
    workdir: String,
    /// `(destination in the image, source directory in the context)`.
    copies: Vec<(String, String)>,
    /// What a copy from an image built elsewhere places: no file of the repository.
    foreign: Vec<String>,
    /// The entries of every `ENV PYTHONPATH`, as normalised image paths.
    python_path: Vec<String>,
}

fn stages(text: &str) -> Vec<Stage> {
    let mut stages: Vec<Stage> = Vec::new();
    let mut stage = Stage::default();
    for line in logical_lines(text) {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((&line, ""));
        match word.to_ascii_uppercase().as_str() {
            "FROM" => {
                stages.push(std::mem::take(&mut stage));
                let mut args = words(rest);
                args.retain(|w| !w.starts_with("--"));
                // A base image that is no earlier stage starts at the image root.
                let base = args.first().and_then(|base| stage_called(&stages, base));
                stage = base.map_or_else(Stage::default, Clone::clone);
                stage.name = match args.as_slice() {
                    [_, keyword, name, ..] if keyword.eq_ignore_ascii_case("as") => {
                        Some(name.to_ascii_lowercase())
                    }
                    _ => None,
                };
            }
            "WORKDIR" => {
                if let Some(dir) = image_path(&stage.workdir, rest.trim()) {
                    stage.workdir = dir;
                }
            }
            "ENV" => {
                for (key, value) in env_pairs(rest) {
                    if key == "PYTHONPATH" {
                        let entries = path_entries(&stage.workdir, &value);
                        stage.python_path.extend(entries);
                    }
                }
            }
            "COPY" | "ADD" => stage.copy(&stages, rest),
            _ => {}
        }
    }
    stages.push(stage);
    stages
}

/// The last stage so far that `name` names.
fn stage_called<'s>(stages: &'s [Stage], name: &str) -> Option<&'s Stage> {
    let name = name.to_ascii_lowercase();
    (stages.iter().rev()).find(|stage| stage.name.as_ref() == Some(&name))
}

impl Stage {
    fn copy(&mut self, stages: &[Stage], rest: &str) {
        let mut args = words(rest);
        let from = (args.iter()).find_map(|w| w.strip_prefix("--from=").map(str::to_string));
        args.retain(|w| !w.starts_with("--"));
        let Some(destination) = args.pop().and_then(|d| image_path(&self.workdir, &d)) else {
            return;
        };
        args.retain(|source| !source.contains(['*', '?', '[', '$']));
        let Some(from) = from else {
            self.copies.extend(args.iter().map(|source| {
                let source = source.trim_start_matches("./").trim_end_matches('/');
                (destination.clone(), source.to_string())
            }));
            return;
        };
        // `stages` opens with what precedes the first `FROM`: stage 0 is its second.
        let numbered = from.parse::<usize>().map_or(None, |at| stages.get(at + 1));
        let Some(stage) = numbered.or_else(|| stage_called(stages, &from)) else {
            if !from.contains('$') {
                self.foreign.push(destination);
            }
            return;
        };
        for source in args.iter().filter_map(|source| image_path("", source)) {
            for (placed, origin) in &stage.copies {
                let inside = below(&source, placed)
                    .and_then(|rest| Some((destination.clone(), join(origin, rest)?)));
                let beneath = below(placed, &source)
                    .and_then(|rest| Some((join(&destination, rest)?, origin.clone())));
                self.copies.extend(inside.or(beneath));
                self.copies.truncate(MAX_COPIES);
            }
        }
    }

    /// Whether an image built elsewhere is what holds `entry`.
    fn is_foreign(&self, entry: &str) -> bool {
        (self.foreign.iter()).any(|placed| below(entry, placed).is_some())
    }

    /// The repository directories behind `entry`: what a copy puts at it, and what
    /// a copy puts below it. Empty when no copy of the image names it.
    fn repository_dirs(&self, files: &Files, context: &[&str], entry: &str) -> Vec<String> {
        let mut found = Vec::new();
        for (destination, source) in &self.copies {
            let inside = below(entry, destination).and_then(|rest| join(source, rest));
            let beneath = below(destination, entry).and_then(|_| join(source, ""));
            for from in [inside, beneath].into_iter().flatten() {
                for base in context {
                    if let Some(dir) = join(base, &from).filter(|d| files.is_dir(d)) {
                        found.push(dir);
                    }
                }
            }
        }
        found
    }
}

/// The path of `path` below `prefix`, `""` for the prefix itself.
fn below<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    let rest = path.strip_prefix(prefix)?;
    rest.strip_prefix('/')
        .or_else(|| rest.is_empty().then_some(""))
}

/// An image path against the working directory, without its leading slash.
fn image_path(workdir: &str, path: &str) -> Option<String> {
    match path.strip_prefix('/') {
        Some(absolute) => join("", absolute),
        None => join(workdir, path),
    }
}

fn path_entries(workdir: &str, value: &str) -> Vec<String> {
    value
        .split(':')
        .filter(|entry| !entry.is_empty() && !entry.contains("PYTHONPATH"))
        .filter_map(|entry| image_path(workdir, entry))
        .collect()
}

/// Instructions with their backslash continuations joined and comments dropped.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('#') {
            continue;
        }
        match line.strip_suffix('\\') {
            Some(more) => {
                current.push_str(more);
                current.push(' ');
            }
            None => {
                current.push_str(line);
                let done = std::mem::take(&mut current);
                if !done.trim().is_empty() {
                    lines.push(done.trim().to_string());
                }
            }
        }
    }
    lines
}

/// The words of an instruction, a quoted run one word with its quotes dropped.
/// A JSON array (`COPY ["a", "b"]`) is its strings.
fn words(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.starts_with('[') {
        if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
            return list;
        }
    }
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None if c.is_whitespace() => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// `KEY=value KEY2=value` or the older `KEY value`.
fn env_pairs(rest: &str) -> Vec<(String, String)> {
    let words = words(rest);
    if words.first().is_some_and(|w| !w.contains('=')) {
        let (key, value) = rest
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((rest, ""));
        return vec![(
            key.to_string(),
            value.trim().trim_matches(['"', '\'']).to_string(),
        )];
    }
    words
        .iter()
        .filter_map(|w| w.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
