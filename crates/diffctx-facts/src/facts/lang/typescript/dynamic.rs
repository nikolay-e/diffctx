//! A namespace import read by a key the text does not spell (`m[name]`,
//! `Reflect.get(m, name)`) reaches any export of that module: a computed name.

use super::{field, kids, span, string_value, text};
use crate::facts::{Fact, Import, ImportKind, Star};
use std::collections::HashSet;
use tree_sitter::Node;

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
    if namespaces.is_empty() {
        return found;
    }
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some((module, key)) = access(src, node) {
            if namespaces.contains(text(src, unwrapped(module))) && !is_literal(src, key) {
                found.push(Fact::ComputedName {
                    site: span(node),
                    member: false,
                    class: None,
                    builds: false,
                    prefix: prefix(src, key),
                });
            }
        }
        stack.extend(kids(node));
    }
    found
}

/// The receiver and the key of `m[key]` and `Reflect.get(m, key)`.
fn access<'t>(src: &str, node: Node<'t>) -> Option<(Node<'t>, Node<'t>)> {
    match node.kind() {
        "subscript_expression" => Some((field(node, "object")?, field(node, "index")?)),
        "call_expression" => {
            let function = field(node, "function")?;
            let reflect = field(function, "object")?;
            if function.kind() != "member_expression"
                || text(src, reflect) != "Reflect"
                || text(src, field(function, "property")?) != "get"
            {
                return None;
            }
            let mut arguments = kids(field(node, "arguments")?)
                .into_iter()
                .filter(|argument| argument.is_named() && argument.kind() != "comment");
            Some((arguments.next()?, arguments.next()?))
        }
        _ => None,
    }
}

/// `(m as any)`, `m!`: the value under the cast.
fn unwrapped(mut node: Node<'_>) -> Node<'_> {
    while matches!(
        node.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "non_null_expression"
            | "satisfies_expression"
    ) {
        match kids(node).into_iter().find(|child| child.is_named()) {
            Some(inner) => node = inner,
            None => break,
        }
    }
    node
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
