//! How the namespace `globals()` or `locals()` returns is read.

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
