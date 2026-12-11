use std::ops::Range;

use tree_sitter::Node;

use super::{
    Binding, KotlinFacts, child, declared_name, declared_type, elvis_source, first_child_type,
    first_user_type, initializer_call, last_type_name, name_of, name_text, text, written_type,
};

/// Types whose type argument is their element.
const SEQUENCES: &str =
    "List MutableList ArrayList Set MutableSet Collection Iterable Sequence Array";

/// Methods whose lambda takes the element as its one parameter.
const ELEMENT_METHODS: &str = "map mapNotNull flatMap filter filterNot forEach onEach any all none \
    count find first firstOrNull last lastOrNull sumOf groupBy associateBy associateWith partition \
    sortedBy sortedByDescending maxByOrNull minByOrNull distinctBy takeWhile dropWhile";

/// Methods that give back the elements they were called on.
const ELEMENT_STEPS: &str = "filter filterNot filterNotNull sorted sortedBy sortedDescending \
    sortedByDescending reversed distinct distinctBy take drop takeWhile dropWhile onEach toList \
    toSet asSequence";

pub(crate) fn listed(words: &str, word: &str) -> bool {
    words.split(' ').any(|w| w == word)
}

/// The type argument a written sequence type holds: `List<Cart>` is `Cart`.
fn first_child_element(node: &Node, bytes: &[u8]) -> Option<String> {
    let user_type = first_user_type(written_type(node)?)?;
    if !listed(SEQUENCES, &last_type_name(user_type, bytes)?) {
        return None;
    }
    last_type_name(
        child(child(user_type, "type_arguments")?, "type_projection")?,
        bytes,
    )
}

/// The receiver and the name of a `receiver.method(…)` call.
fn method_call<'t>(call: Node<'t>, bytes: &'t [u8]) -> Option<(Node<'t>, &'t str)> {
    let callee = call
        .named_child(0)
        .filter(|c| c.kind() == "navigation_expression")?;
    let method = child(callee, "navigation_suffix")
        .and_then(|s| child(s, "simple_identifier"))
        .and_then(|n| text(n, bytes))?;
    Some((callee.named_child(0)?, method))
}

/// What the sequence an expression walks is made of, when it is a typed name
/// or a typed name through the methods that keep its elements.
pub(crate) fn element_of(expression: Node, bytes: &[u8], facts: &KotlinFacts) -> Option<String> {
    match expression.kind() {
        "simple_identifier" => {
            let name = name_text(expression, bytes)?;
            facts
                .binding_at(name, expression.start_byte())?
                .element
                .clone()
        }
        "call_expression" => {
            let (receiver, method) = method_call(expression, bytes)?;
            listed(ELEMENT_STEPS, method).then(|| element_of(receiver, bytes, facts))?
        }
        _ => None,
    }
}

/// What the parameter of a lambda or a loop holds: the element of the sequence
/// `receiver.map { … }` or `for (x in receiver)` walks.
fn walked_element(node: &Node, bytes: &[u8], facts: &KotlinFacts) -> Option<String> {
    if node.kind() == "for_statement" {
        let mut cursor = node.walk();
        let walked = node
            .children(&mut cursor)
            .skip_while(|c| c.kind() != "in")
            .nth(1)?;
        return element_of(walked, bytes, facts);
    }
    let call = (node.parent().filter(|p| p.kind() == "annotated_lambda"))
        .and_then(|a| a.parent())
        .and_then(|s| s.parent())
        .filter(|c| c.kind() == "call_expression")?;
    let (receiver, method) = method_call(call, bytes)?;
    listed(ELEMENT_METHODS, method).then(|| element_of(receiver, bytes, facts))?
}

/// What a type test or a cast proves about a name: inside the code the test
/// guards, the name has the tested type (`if (x is Repo) x.load()`).
pub(super) fn narrowings(node: &Node, bytes: &[u8]) -> Vec<Binding> {
    let mut cursor = node.walk();
    let Some(tested) = node
        .children(&mut cursor)
        .find(|c| matches!(c.kind(), "user_type" | "nullable_type"))
    else {
        return Vec::new();
    };
    let is_when_test = node.kind() == "type_test";
    let subject = if is_when_test {
        when_subject(node)
    } else {
        node.named_child(0)
            .filter(|s| s.kind() == "simple_identifier")
    };
    let (Some(subject), Some(type_name)) = (subject, last_type_name(tested, bytes)) else {
        return Vec::new();
    };
    let from = if is_when_test {
        node.start_byte()
    } else {
        subject.end_byte()
    };
    let Some(between) = bytes.get(from..tested.start_byte()) else {
        return Vec::new();
    };
    let operator: String = String::from_utf8_lossy(between)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let Some(name) = name_text(subject, bytes) else {
        return Vec::new();
    };
    let holds: Vec<(usize, usize)> = match (node.kind(), operator.as_str()) {
        ("as_expression", "as") => statement_tail(node).into_iter().collect(),
        ("type_test", "is") => when_entry_scope(node).into_iter().collect(),
        ("check_expression", "is") => flow_scopes(node, bytes, false),
        ("check_expression", "!is") => flow_scopes(node, bytes, true),
        _ => Vec::new(),
    };
    holds
        .into_iter()
        .map(|(start, end)| {
            Binding::new(
                name.to_string(),
                Some(type_name.clone()),
                start,
                node.start_byte()..end,
            )
        })
        .collect()
}

/// The name a `when (x)` tests, when it is a plain one.
fn when_subject<'t>(test: &Node<'t>) -> Option<Node<'t>> {
    let when = std::iter::successors(test.parent(), Node::parent)
        .find(|p| p.kind() == "when_expression")?;
    let subject = child(when, "when_subject")?;
    if child(subject, "variable_declaration").is_some() {
        return None;
    }
    subject
        .named_child(0)
        .filter(|s| s.kind() == "simple_identifier")
}

/// A `when` entry `is T -> …` with that one condition: the entry's body.
fn when_entry_scope(test: &Node) -> Option<(usize, usize)> {
    let condition = test.parent().filter(|c| c.kind() == "when_condition")?;
    let entry = condition.parent().filter(|e| e.kind() == "when_entry")?;
    let mut cursor = entry.walk();
    let conditions = entry
        .children(&mut cursor)
        .filter(|c| c.kind() == "when_condition")
        .count();
    (conditions == 1).then(|| (test.end_byte(), entry.end_byte()))
}

/// The rest of the block after a statement.
fn statement_tail(statement: &Node) -> Option<(usize, usize)> {
    let block = statement.parent().filter(|p| p.kind() == "statements")?;
    Some((statement.end_byte(), block.end_byte()))
}

/// Where `x is T` (or `x !is T`) leaves `x` typed: through the `&&` chain it
/// sits in, the branch an `if` or `while` takes on it, the entry of a
/// subjectless `when`, the rest of the block after `require(x is T)` and
/// after `if (x !is T) return`.
fn flow_scopes(test: &Node, bytes: &[u8], negated: bool) -> Vec<(usize, usize)> {
    let mut at = *test;
    let mut reach = test.end_byte();
    while let Some(parent) = at.parent() {
        match parent.kind() {
            "parenthesized_expression" => {}
            "value_argument" | "value_arguments" | "call_suffix" | "when_condition" if !negated => {
            }
            "conjunction_expression" if !negated => reach = parent.end_byte(),
            "if_expression"
                if parent
                    .child_by_field_name("condition")
                    .is_some_and(|c| c.id() == at.id()) =>
            {
                return branch_scopes(&parent, test, negated);
            }
            "while_statement" if !negated => {
                return child(parent, "control_structure_body")
                    .map(|body| (test.end_byte(), body.end_byte()))
                    .into_iter()
                    .collect();
            }
            "when_entry" if !negated && at.kind() == "when_condition" => {
                return vec![(test.end_byte(), parent.end_byte())];
            }
            "call_expression" if !negated && is_guard_call(&parent, bytes) => {
                return statement_tail(&parent).into_iter().collect();
            }
            _ => break,
        }
        at = parent;
    }
    if reach > test.end_byte() {
        vec![(test.end_byte(), reach)]
    } else {
        Vec::new()
    }
}

/// `require(…)`, `check(…)` and `assert(…)` fail unless the condition holds.
fn is_guard_call(call: &Node, bytes: &[u8]) -> bool {
    call.named_child(0)
        .filter(|callee| callee.kind() == "simple_identifier")
        .and_then(|callee| text(callee, bytes))
        .is_some_and(|name| matches!(name, "require" | "check" | "assert"))
}

/// What a test that is a whole `if` condition proves: in the branch it takes,
/// and, when the other branch ends the block, in the statements after it.
fn branch_scopes(branch: &Node, test: &Node, negated: bool) -> Vec<(usize, usize)> {
    let then = branch.child_by_field_name("consequence");
    let otherwise = branch.child_by_field_name("alternative");
    if !negated {
        return then
            .map(|b| (test.end_byte(), b.end_byte()))
            .into_iter()
            .collect();
    }
    if let Some(other) = otherwise {
        return vec![(other.start_byte(), other.end_byte())];
    }
    match statement_tail(branch) {
        Some(tail) if then.is_some_and(|b| ends_in_jump(&b)) => vec![tail],
        _ => Vec::new(),
    }
}

fn ends_in_jump(body: &Node) -> bool {
    let holder = child(*body, "statements").unwrap_or(*body);
    let mut cursor = holder.walk();
    let last = holder
        .named_children(&mut cursor)
        .filter(|c| !matches!(c.kind(), "line_comment" | "multiline_comment"))
        .last();
    last.is_some_and(|l| l.kind() == "jump_expression")
}

/// A local `val`/`var` (or a local `fun`, which shadows by name too).
pub(super) fn local_binding(node: &Node, bytes: &[u8], bindings: &mut Vec<Binding>) {
    let Some(name) = declared_name(node, bytes) else {
        return;
    };
    let Some(scope) = enclosing_scope(node) else {
        return;
    };
    // A local `val` is not in scope in its own initializer, so
    // `val p = p(…)` calls the outer `p`; a local `fun` is, for recursion.
    let start = if node.kind() == "property_declaration" {
        node.end_byte()
    } else {
        node.start_byte()
    };
    bindings.push(Binding {
        init_call: initializer_call(node, bytes),
        alias: elvis_source(node, bytes),
        element: child(*node, "variable_declaration").and_then(|v| first_child_element(&v, bytes)),
        ..Binding::new(name, declared_type(node, bytes), start, scope)
    });
}

/// Parameters, lambda parameters, loop and `catch` variables.
pub(super) fn parameter_bindings(node: &Node, bytes: &[u8], facts: &mut KotlinFacts) {
    let scope = match node.kind() {
        "parameter" => std::iter::successors(node.parent(), Node::parent)
            .find(|p| {
                matches!(
                    p.kind(),
                    "function_declaration" | "secondary_constructor" | "anonymous_function"
                )
            })
            .map(|f| f.byte_range()),
        _ => Some(node.byte_range()),
    };
    let Some(scope) = scope else {
        return;
    };
    let mut element = walked_element(node, bytes, facts);
    let implicit = node.kind() == "lambda_literal"
        && child(*node, "lambda_parameters").is_none()
        && (element.is_some() || facts.binding_at("it", node.start_byte()).is_some());
    let bindings = &mut facts.bindings;
    if implicit {
        let it = Binding::new("it".to_string(), element.take(), scope.start, scope.clone());
        bindings.push(it);
    }
    let mut push = |n: Node| {
        if let Some(name) = name_of(&n, bytes) {
            let written = first_child_type(&n, bytes);
            bindings.push(Binding {
                element: first_child_element(&n, bytes),
                ..Binding::new(
                    name,
                    written.or_else(|| element.take()),
                    scope.start,
                    scope.clone(),
                )
            });
        }
    };
    match node.kind() {
        "parameter" => push(*node),
        _ => {
            let holder = child(*node, "lambda_parameters").unwrap_or(*node);
            let mut cursor = holder.walk();
            let vars: Vec<Node> = holder
                .children(&mut cursor)
                .filter(|c| c.kind() == "variable_declaration")
                .collect();
            for v in vars {
                push(v);
            }
            if node.kind() == "catch_block" {
                let mut cursor = node.walk();
                if let Some(id) = node
                    .children(&mut cursor)
                    .find(|c| c.kind() == "simple_identifier")
                {
                    if let Some(name) = name_text(id, bytes) {
                        bindings.push(Binding::new(
                            name.to_string(),
                            first_child_type(node, bytes),
                            scope.start,
                            scope.clone(),
                        ));
                    }
                }
            }
        }
    }
}

fn enclosing_scope(node: &Node) -> Option<Range<usize>> {
    std::iter::successors(node.parent(), Node::parent)
        .find(|p| {
            matches!(
                p.kind(),
                "statements"
                    | "function_body"
                    | "lambda_literal"
                    | "control_structure_body"
                    | "anonymous_initializer"
            )
        })
        .map(|s| s.byte_range())
}
