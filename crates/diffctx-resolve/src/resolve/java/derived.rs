//! The members an annotation processor writes into a Java file by rule. Each is keyed to
//! the declaration it is derived from, so a call of `getOwner()` is a call of the field.

use std::collections::HashSet;

use super::header::parse_sig;
use super::jvm::{Projected, after_prefix, capitalised, parens, path_of, projected};
use super::{RECEIVER, is_type};
use crate::resolve::is_callable;
use diffctx_facts::facts::{Def, DefKind, Fact, FileFacts, Name, Star, Visibility};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Made {
    Getter,
    Setter,
    With,
    Builder,
    Implementation,
}

/// The package and the name of an annotation, and what it writes.
const RULES: [(&str, &str, &[Made]); 8] = [
    ("lombok", "Getter", &[Made::Getter]),
    ("lombok", "Setter", &[Made::Setter]),
    ("lombok", "Data", &[Made::Getter, Made::Setter]),
    ("lombok", "Value", &[Made::Getter]),
    ("lombok", "With", &[Made::With]),
    ("lombok", "Builder", &[Made::Builder]),
    ("lombok.experimental", "SuperBuilder", &[Made::Builder]),
    ("org.mapstruct", "Mapper", &[Made::Implementation]),
];

/// What `def` writes after its annotation `package.name`; `None` when it has none.
fn stated<'a>(file: &FileFacts, def: &'a Def, package: &str, name: &str) -> Option<&'a str> {
    def.decorators.iter().find(|d| d.as_str() == name)?;
    let text = def.signature.as_deref()?;
    let mut written = format!("@{package}.{name}");
    if !text.contains(&written) {
        let imported = file.blob.facts.iter().any(|fact| {
            matches!(fact, Fact::Import(import) if import.module.as_str() == package
                && (import.star == Star::Glob
                    || import.names.iter().any(|(n, _)| n.as_str() == name)))
        });
        written = imported.then(|| format!("@{name}"))?;
    }
    let after = text[text.find(&written)? + written.len()..].trim_start();
    let arguments = parens(after).filter(|_| after.starts_with('('));
    Some(arguments.map_or("", |(open, close)| &after[open..close]))
}

/// What the annotation of `def` that writes `made` says; `None` when none does.
fn writes<'a>(file: &FileFacts, def: &'a Def, made: Made) -> Option<&'a str> {
    let mut rules = RULES.iter().filter(|(.., all)| all.contains(&made));
    rules.find_map(|(package, name, _)| stated(file, def, package, name))
}

/// The derived members of every type of `file`. A method the type writes itself is not
/// derived, whatever its parameters.
pub(super) fn members(file: &FileFacts) -> Vec<Projected> {
    let own: HashSet<Vec<Name>> = (file.defs())
        .filter(|d| is_type(d.kind) || is_callable(d.kind))
        .map(path_of)
        .collect();
    let mut out = Vec::new();
    let mut emit = |of: &Def, container: &[Name], name: &str, header: String| {
        if own.contains(&[container, &[Name::new(name)]].concat()) {
            return;
        }
        let kind = if header.contains(" class ") {
            DefKind::Class
        } else {
            DefKind::Method
        };
        let key = file.key(&of.local);
        let mut item = projected(of, &key, container.to_vec(), name, kind, header);
        item.def.visibility = Visibility::Public;
        out.push(item);
    };
    for holder in file.defs().filter(|d| is_type(d.kind)) {
        let (name, path) = (holder.local.name.as_str(), path_of(holder));
        if writes(file, holder, Made::Implementation).is_some() {
            let written = format!("{name}Impl");
            let header = format!("public class {written} extends {name}");
            emit(holder, &holder.local.container, &written, header);
        }
        let builder = format!("{name}Builder");
        let inside = [path.as_slice(), &[Name::new(&builder)]].concat();
        let built = writes(file, holder, Made::Builder).is_some();
        if built {
            let text = holder.signature.as_deref().unwrap_or("");
            let base = (parse_sig(holder.kind, text).supers.into_iter())
                .next()
                .filter(|_| text.contains(" extends "))
                .map_or_else(String::new, |base| format!(" extends {base}Builder"));
            let header = format!("public static class {builder}{base}");
            emit(holder, &path, &builder, header);
            let header = format!("public static {builder} builder()");
            emit(holder, &path, "builder", header);
            let header = format!("public {builder} toBuilder()");
            emit(holder, &path, "toBuilder", header);
            emit(holder, &inside, "build", format!("public {name} build()"));
        }
        let fields = file.defs().filter(|d| d.kind == DefKind::Field);
        for field in fields.filter(|d| d.local.container == path) {
            let sig = parse_sig(field.kind, field.signature.as_deref().unwrap_or(""));
            if sig.has("static") {
                continue;
            }
            let raw = field.local.name.as_str();
            // An array has no type the engine follows.
            let ty = sig.declared.as_deref().unwrap_or("Object[]");
            let flag = ty == "boolean";
            let bean = after_prefix(raw, "is")
                .filter(|_| flag)
                .map_or_else(|| capitalised(raw), str::to_string);
            // The field's own annotation wins over its type's.
            let made = |made: Made| {
                let said = writes(file, field, made).or_else(|| writes(file, holder, made));
                said.is_some_and(|said| !said.contains("NONE"))
            };
            let fluent = [field, holder].into_iter().any(|d| {
                stated(file, d, "lombok.experimental", "Accessors")
                    .is_some_and(|said| said.replace(' ', "").contains("fluent=true"))
            });
            let named = |prefix: &str| {
                if fluent {
                    raw.to_string()
                } else {
                    format!("{prefix}{bean}")
                }
            };
            if made(Made::Getter) {
                let name = named(if flag { "is" } else { "get" });
                emit(field, &path, &name, format!("public {ty} {name}()"));
            }
            let mut takes = |inside: &[Name], name: &str| {
                let header = format!("public {RECEIVER} {name}({ty} value)");
                emit(field, inside, name, header);
            };
            if made(Made::Setter) && !sig.has("final") {
                takes(&path, &named("set"));
            }
            if made(Made::With) {
                takes(&path, &format!("with{bean}"));
            }
            if built {
                takes(&inside, raw);
            }
        }
    }
    out
}
