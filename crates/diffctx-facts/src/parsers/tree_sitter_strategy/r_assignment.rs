use tree_sitter::Node;

/// R names `f <- function(x) …` by its `function` keyword: take the assigned name.
pub(super) fn assigned_name(node: &Node, parent: Option<Node>, source: &[u8]) -> Option<String> {
    let assign = parent.filter(|p| p.kind() == "binary_operator")?;
    let lhs = assign
        .child_by_field_name("lhs")
        .filter(|l| l.kind() == "identifier")?;
    let operator = assign.child_by_field_name("operator")?.kind();
    let bound = assign.child_by_field_name("rhs")?.id() == node.id()
        && ["<-", "<<-", "=", ":="].contains(&operator);
    let text = bound.then(|| &source[lhs.byte_range()])?;
    std::str::from_utf8(text).ok().map(str::to_string)
}
