//! How the namespace `globals()` or `locals()` returns is read.

use super::Walker;
use crate::facts::Fact;
use tree_sitter::Node;

/// Whether the namespace is indexed (`globals()[k]`, `globals().get(k)`) rather than
/// handed on whole (`render(**locals())`).
pub(super) fn looked_up_by_key(call: Node) -> bool {
    call.parent().is_some_and(|parent| match parent.kind() {
        "subscript" => parent.child_by_field_name("value") == Some(call),
        "attribute" => parent.child_by_field_name("object") == Some(call),
        _ => false,
    })
}

/// The key a lookup spells: the index of `globals()[k]`, the first argument of
/// `globals().get(k)`. A namespace read any other way (`.items()`) names no key.
pub(super) fn lookup_key<'t>(call: Node<'t>, source: &[u8]) -> Option<Node<'t>> {
    let parent = call.parent()?;
    if parent.kind() == "subscript" {
        return parent.child_by_field_name("subscript");
    }
    let method = parent.child_by_field_name("attribute")?;
    let lookup = parent.parent()?;
    if source.get(method.byte_range()) != Some(b"get".as_slice())
        || lookup.child_by_field_name("function") != Some(parent)
    {
        return None;
    }
    lookup.child_by_field_name("arguments")?.named_child(0)
}

/// The functions that give the namespace of their argument: `vars(core)[k]`.
pub(super) const DICT_OF: [&str; 1] = ["vars"];

/// The attributes that hold the namespace of their object: `core.__dict__[k]`.
const DICT_ATTRIBUTES: [&str; 1] = ["__dict__"];

impl<'t> Walker<'t> {
    /// A name looked up on `receiver` by a key the text does not spell (`getattr(core, k)`,
    /// `vars(core)[k]`). A receiver an import binds may be a module, whose functions the
    /// name can reach; any other receiver reaches members only.
    pub(super) fn computed_access(
        &mut self,
        site: Node<'t>,
        receiver: Option<&Node<'t>>,
        key: Option<Node<'t>>,
    ) {
        if key.is_some_and(|k| self.plain_string(k).is_some()) {
            return;
        }
        let module = receiver.is_some_and(|r| self.imported(*r));
        let prefix = key.and_then(|k| self.literal_prefix(k));
        self.computed_name(site, !module, false, prefix);
    }

    /// `X.__dict__[k]`.
    pub(super) fn dict_lookup(&mut self, subscript: Node<'t>) {
        let Some(namespace) = subscript.child_by_field_name("value") else {
            return;
        };
        let holder = namespace.child_by_field_name("attribute");
        if namespace.kind() == "attribute"
            && holder.is_some_and(|a| DICT_ATTRIBUTES.contains(&self.text(a)))
        {
            let receiver = namespace.child_by_field_name("object");
            self.computed_access(
                subscript,
                receiver.as_ref(),
                subscript.child_by_field_name("subscript"),
            );
        }
    }

    /// Whether an import before this point binds `receiver`'s name.
    fn imported(&self, receiver: Node<'t>) -> bool {
        let name = self.text(receiver);
        receiver.kind() == "identifier"
            && self.facts.iter().any(|fact| match fact {
                Fact::Import(i) if i.names.is_empty() => match &i.default {
                    Some(alias) => alias.as_str() == name,
                    None => i.module.as_str().split('.').next() == Some(name),
                },
                Fact::Import(i) => i
                    .names
                    .iter()
                    .any(|(imported, alias)| alias.as_ref().unwrap_or(imported).as_str() == name),
                _ => false,
            })
    }
}
