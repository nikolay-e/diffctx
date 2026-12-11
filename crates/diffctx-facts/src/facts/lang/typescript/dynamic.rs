//! A name the text does not spell reaches a definition: a namespace import read by a
//! computed key (`m[name]`, `Reflect.get(m, name)`) or enumerated (`Object.values(m)`),
//! and a member called through a computed key (`x[name]()`).

use super::{field, kids, span, string_value, text, unwrapped};
use crate::facts::{Fact, Import, ImportKind, Star};
use std::collections::HashSet;
use tree_sitter::Node;

/// The `Object` methods that hand out every property value of their argument.
const ENUMERATORS: &[&str] = &["values", "entries"];

pub(super) fn computed_names(src: &str, root: Node<'_>, facts: &[Fact]) -> Vec<Fact> {
    let namespaces: HashSet<&str> = facts
        .iter()
        .filter_map(|fact| match fact {
            Fact::Import(Import {
                star: Star::Alias(alias),
                kind,
                ..
            }) if *kind != ImportKind::TypeOnly => Some(alias.as_str()),
            _ => None,
        })
        .collect();
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        found.extend(computed(src, node, &namespaces));
        stack.extend(kids(node));
    }
    found
}

fn computed(src: &str, node: Node<'_>, namespaces: &HashSet<&str>) -> Option<Fact> {
    let (member, prefix) = match access(src, node) {
        Some((module, key)) => {
            let on_namespace = namespaces.contains(text(src, unwrapped(module)));
            if !on_namespace || key.is_some_and(|key| is_literal(src, key)) {
                return None;
            }
            (false, key.and_then(|key| prefix(src, key)))
        }
        None => {
            let callee = field(node, "function").filter(|callee| {
                node.kind() == "call_expression" && callee.kind() == "subscript_expression"
            })?;
            if is_literal(src, field(callee, "index")?) {
                return None;
            }
            (true, None)
        }
    };
    Some(Fact::ComputedName {
        site: span(node),
        member,
        class: None,
        builds: false,
        prefix,
    })
}

/// The receiver and the key, when the access spells one, of `m[key]`,
/// `Reflect.get(m, key)` and `Object.values(m)`.
fn access<'t>(src: &str, node: Node<'t>) -> Option<(Node<'t>, Option<Node<'t>>)> {
    match node.kind() {
        "subscript_expression" => Some((field(node, "object")?, Some(field(node, "index")?))),
        "call_expression" => {
            let function = field(node, "function")?;
            let object = field(function, "object")?;
            let property = text(src, field(function, "property")?);
            let reflect = text(src, object) == "Reflect" && property == "get";
            if function.kind() != "member_expression"
                || !(reflect || text(src, object) == "Object" && ENUMERATORS.contains(&property))
            {
                return None;
            }
            let mut arguments = kids(field(node, "arguments")?)
                .into_iter()
                .filter(|argument| argument.is_named() && argument.kind() != "comment");
            Some((
                arguments.next()?,
                reflect.then(|| arguments.next()).flatten(),
            ))
        }
        _ => None,
    }
}

fn is_literal(src: &str, key: Node<'_>) -> bool {
    key.kind() == "number" || string_value(src, key).is_some()
}

/// The literal a name starts with: `"on_" + event`, `` `on_${event}` ``.
fn prefix(src: &str, key: Node<'_>) -> Option<String> {
    let start = match key.kind() {
        "binary_expression" if text(src, field(key, "operator")?) == "+" => {
            return prefix(src, field(key, "left")?);
        }
        "string" => string_value(src, key)?,
        "template_string" => {
            let inner = text(src, key).strip_prefix('`')?;
            inner.split(['$', '\\']).next()?.to_string()
        }
        _ => return None,
    };
    (!start.is_empty()).then_some(start)
}
