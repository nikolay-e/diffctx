//! What the Java and Kotlin readers write once: both walk their tree into the same
//! facts, so the methods that read it the same way are one macro, not two copies.
//! What a language's own syntax decides stays with its reader, as the hooks the macro
//! calls: `kind_of`, `signature`, `name_span`, `assigned`, `construction`, `overrides`
//! and `visibility_of`.

use tree_sitter::Node;

use super::ERROR_RANGES_KEPT;
use super::walker::is_text;

pub(super) const POLL_EVERY: usize = 256;
/// Names an unwrapped binding is followed back through to the one that types it.
pub(super) const MAX_ALIAS_HOPS: usize = 4;

/// Annotations that make a method a test a runner calls.
pub(super) const TEST_ANNOTATIONS: &[&str] = &[
    "Test",
    "ParameterizedTest",
    "RepeatedTest",
    "TestFactory",
    "TestTemplate",
];

/// A leaf of the tree: its bytes, and whether it is a comment.
pub(super) struct Leaf {
    pub start: usize,
    pub end: usize,
    pub comment: bool,
}

/// The non-empty leaves of the tree, each marked a comment when its kind is one of
/// `comments`; `watch` sees every node on the way down. A node the walker hashes by its
/// text (`is_text`) is one leaf, children unread: the text between its children lies in
/// no leaf of its own.
pub(super) fn leaves_of(
    root: Node<'_>,
    comments: &[&str],
    mut watch: impl FnMut(Node<'_>),
) -> Vec<Leaf> {
    let mut leaves = Vec::new();
    let mut cursor = root.walk();
    let mut descending = true;
    loop {
        let node = cursor.node();
        if descending {
            watch(node);
            let text = is_text(node.kind());
            if (node.child_count() == 0 || text) && node.end_byte() > node.start_byte() {
                leaves.push(Leaf {
                    start: node.start_byte(),
                    end: node.end_byte(),
                    comment: comments.contains(&node.kind()),
                });
            }
            if !text && cursor.goto_first_child() {
                continue;
            }
        }
        if cursor.goto_next_sibling() {
            descending = true;
            continue;
        }
        if !cursor.goto_parent() {
            break;
        }
        descending = false;
    }
    leaves
}

/// The error lines (sorted, distinct) as merged ranges.
pub(super) fn error_ranges(lines: &[u32]) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for &line in lines {
        match ranges.last_mut() {
            Some(last) if line <= last.1 + 1 => last.1 = line,
            _ => ranges.push((line, line)),
        }
    }
    ranges.truncate(ERROR_RANGES_KEPT);
    ranges
}

/// The reader methods that Java and Kotlin share, written once.
macro_rules! shared_reader_methods {
    () => {
        fn tick(&mut self) -> bool {
            self.ticks += 1;
            if self.ticks % POLL_EVERY == 0 && expired(self.budget) {
                self.halted = true;
            }
            self.halted
        }

        fn span(&self, range: Range<usize>) -> Span {
            self.line_starts.span(range)
        }

        fn slice(&self, range: Range<usize>) -> &'a str {
            let end = range.end.min(self.bytes.len());
            let start = range.start.min(end);
            std::str::from_utf8(&self.bytes[start..end]).unwrap_or("")
        }

        fn package(&mut self) {
            let Some(package) = self.read.package.as_deref() else {
                return;
            };
            let at = self
                .line_starts
                .iter()
                .copied()
                .find(|start| {
                    self.slice(*start..(*start + 7).min(self.bytes.len()))
                        .starts_with("package")
                })
                .unwrap_or(0);
            let end = self
                .slice(at..(at + 512).min(self.bytes.len()))
                .find('\n')
                .map_or((at + 512).min(self.bytes.len()), |n| at + n);
            self.facts.push(Fact::Import(Import {
                site: self.span(at..end.max(at + 1)),
                enclosing: Scope::Module,
                module: ModulePath::new(package),
                relative: 0,
                kind: ImportKind::SideEffect,
                names: Vec::new(),
                star: Star::None,
                default: None,
            }));
        }

        fn imports(&mut self) {
            for import in &self.read.imports {
                let line = import.line.saturating_sub(1) as usize;
                let start = self.line_starts.get(line).copied().unwrap_or(0);
                let end = self
                    .line_starts
                    .get(line + 1)
                    .copied()
                    .unwrap_or(self.bytes.len());
                let site = self.span(start..end.max(start + 1));
                let (module, names, star) = if import.wildcard {
                    (import.path.clone(), Vec::new(), Star::Glob)
                } else {
                    let (module, last) = match import.path.rsplit_once('.') {
                        Some((module, last)) => (module.to_string(), last),
                        None => (String::new(), import.path.as_str()),
                    };
                    let alias = import.alias.as_deref().map(Name::new);
                    (module, vec![(Name::new(last), alias)], Star::None)
                };
                self.facts.push(Fact::Import(Import {
                    site,
                    enclosing: Scope::Module,
                    module: ModulePath::new(module),
                    relative: 0,
                    kind: ImportKind::Static,
                    names,
                    star,
                    default: None,
                }));
            }
        }

        /// The blob the reader's facts make: the unread lines, the deadline, the framework
        /// facts and the lexical spans.
        fn into_blob(self, mut blob: BlobFacts, text: &[u8], root: Node<'_>) -> BlobFacts {
            let lines = super::jvm::error_ranges(&self.read.error_lines);
            if !lines.is_empty() {
                blob.parse_error(lines);
            }
            if self.halted {
                blob.deadline();
            }
            blob.facts = self.facts;
            crate::facts::framework::derive_in(&mut blob, text);
            blob.record_lexical(root, text);
            blob.in_source_order();
            blob
        }

        fn definitions(&mut self) {
            let decls = &self.read.declarations;
            let mut keys: Vec<LocalKey> = Vec::with_capacity(decls.len());
            let mut seen: Vec<(Vec<Name>, Name, Namespace, bool, u16)> = Vec::new();
            for d in decls {
                // A Swift `extension T` is a definition that extends `T`, as a Kotlin
                // extension function extends its receiver type.
                let extends = d.kind == "extension";
                let extension = d.receiver.is_some() || extends;
                let mut container: Vec<Name> =
                    d.owners.iter().map(|o| Name::new(o.as_str())).collect();
                if let Some(receiver) = &d.receiver {
                    container.push(Name::new(receiver.as_str()));
                }
                let ns = if d.is_type() || extends {
                    Namespace::Type
                } else {
                    Namespace::Value
                };
                let name = Name::new(d.name.as_str());
                let at = seen.iter_mut().find(|(c, n, s, e, _)| {
                    *c == container && *n == name && *s == ns && *e == extension
                });
                let twin = match at {
                    Some(entry) => {
                        entry.4 += 1;
                        entry.4
                    }
                    None => {
                        seen.push((container.clone(), name.clone(), ns, extension, 0));
                        0
                    }
                };
                let mut key = LocalKey::new(container, name, ns);
                if let Some(receiver) = &d.receiver {
                    key = key.with_disambig(Disambig::ImplOf(TypeName::new(receiver.as_str())));
                } else if extends {
                    key = key.with_disambig(Disambig::ImplOf(TypeName::new(d.name.as_str())));
                } else if twin > 0 {
                    key = key.with_disambig(Disambig::Overload(twin));
                }
                keys.push(key);
            }
            self.keys = keys;
            for index in 0..self.read.declarations.len() {
                if self.tick() {
                    return;
                }
                let def = self.definition(index);
                self.facts.push(Fact::Definition(def));
                self.entry_point(index);
            }
        }

        fn definition(&self, index: usize) -> Def {
            let decls = &self.read.declarations;
            let d = &decls[index];
            let key = self.keys[index].clone();
            let kind = self.kind_of(d);
            let nested = self.nested(index);
            let header = d.header.start.min(d.span.end)..d.header.end.min(d.span.end);
            let body_range = header.end..d.span.end;
            let first = self.leaves.partition_point(|l| l.start < body_range.start);
            let mut tokens: Vec<&[u8]> = Vec::new();
            let mut skip = 0;
            for leaf in &self.leaves[first..] {
                if leaf.end > body_range.end {
                    break;
                }
                while skip < nested.len() && nested[skip].end <= leaf.start {
                    skip += 1;
                }
                let inside = nested
                    .get(skip)
                    .is_some_and(|n| leaf.start >= n.start && leaf.end <= n.end);
                if !leaf.comment && !inside {
                    tokens.push(&self.bytes[leaf.start..leaf.end]);
                }
            }
            let body = hash_tokens(tokens);
            let mut text = Vec::new();
            let mut at = d.span.start;
            for range in &nested {
                text.extend_from_slice(&self.bytes[at.min(range.start)..range.start]);
                at = range.end;
            }
            text.extend_from_slice(&self.bytes[at.min(d.span.end)..d.span.end]);
            Def {
                local: key,
                kind,
                span: self.span(d.span.clone()),
                name_span: self.name_span(d),
                signature: Some(self.signature(d)),
                decorators: d
                    .annotations
                    .iter()
                    .map(|a| Name::new(a.as_str()))
                    .collect(),
                visibility: visibility_of(d),
                body_hash: body.unwrap_or(0),
                text_hash: hash_text(&text),
                doc_hash: self.doc_hash(d.span.start),
                initializer: Default::default(),
            }
        }

        fn entry(&mut self, index: usize, kind: EntryKind) {
            let d = &self.read.declarations[index];
            self.facts.push(Fact::EntryPoint(EntryPoint {
                site: self.name_span(d),
                kind,
                target: Scope::Def(self.keys[index].clone()),
                framework: None,
            }));
        }

        fn references(&mut self) {
            let uses = &self.read.uses;
            let positions: Vec<usize> = uses.iter().map(|u| u.at).collect();
            let owners = self.owners(&positions);
            for (u, owner) in uses.iter().zip(owners) {
                if self.tick() {
                    return;
                }
                let construction = self.construction(u);
                let instantiates = construction.is_some();
                let (receiver, qualifier) = match construction {
                    Some(written) if u.receiver.is_none() => (Receiver::None, written),
                    _ => self.receiver_of(u),
                };
                let use_kind = match u.kind {
                    old::UseKind::Call if instantiates => UseKind::Instantiate,
                    old::UseKind::Call => UseKind::Call,
                    old::UseKind::TypeUse => UseKind::TypeUse,
                    old::UseKind::Reference => UseKind::PassAsValue,
                    old::UseKind::Access if self.assigned(u) => UseKind::Write,
                    old::UseKind::Access => UseKind::Read,
                };
                let site = self.span(u.at..u.at + u.name.len());
                self.facts.push(Fact::Reference(Ref {
                    site,
                    enclosing: self.scope_of(owner),
                    receiver,
                    use_kind,
                    name: Name::new(u.name.as_str()),
                    qualifier,
                }));
            }
            for (index, d) in self.read.declarations.iter().enumerate() {
                if self.overrides(d) {
                    self.facts.push(Fact::Reference(Ref {
                        site: self.name_span(d),
                        enclosing: Scope::Def(self.keys[index].clone()),
                        receiver: Receiver::None,
                        use_kind: UseKind::Override,
                        name: Name::new(d.name.as_str()),
                        qualifier: Vec::new(),
                    }));
                }
            }
        }

        /// A written chain and what its head is, when the head is a local.
        fn chain(&self, at: usize, parts: &[String]) -> (Receiver, Vec<Name>) {
            let mut qualifier: Vec<Name> = parts.iter().map(|p| Name::new(p.as_str())).collect();
            let Some(head) = parts.first() else {
                return (Receiver::None, qualifier);
            };
            let Some(mut binding) = self.read.binding_at(head, at) else {
                return (Receiver::None, qualifier);
            };
            // `if let t = maybe` and `guard let t = maybe` bind a name that has the
            // type of the one it unwraps: the chain goes on from that name, a local
            // of its own or one the resolver finds in scope.
            for _ in 0..MAX_ALIAS_HOPS {
                let (None, None, Some(from)) =
                    (&binding.type_name, &binding.init_call, &binding.alias)
                else {
                    break;
                };
                qualifier[0] = Name::new(from.as_str());
                match self.read.binding_at(from, at) {
                    Some(next) => binding = next,
                    None => return (Receiver::None, qualifier),
                }
            }
            let receiver = if let Some(written) = &binding.type_name {
                Receiver::Typed(TypeName::new(written.as_str()))
            } else if let Some(call) = &binding.init_call {
                let mut chain: Vec<Name> = Vec::new();
                if let Some(receiver) = &call.receiver {
                    chain.push(Name::new(receiver.as_str()));
                }
                chain.push(Name::new(call.callee.as_str()));
                Receiver::CallResult(chain)
            } else {
                Receiver::Unknown
            };
            (receiver, qualifier)
        }

        /// The ranges of the declarations written inside `index`, outermost only.
        fn nested(&self, index: usize) -> Vec<Range<usize>> {
            let decls = &self.read.declarations;
            let span = &decls[index].span;
            let mut out: Vec<Range<usize>> = Vec::new();
            for other in &decls[index + 1..] {
                if other.span.start >= span.end {
                    break;
                }
                if other.span.end > span.end || other.span.start < span.start {
                    continue;
                }
                if out.last().is_some_and(|last| other.span.start < last.end) {
                    continue;
                }
                out.push(other.span.clone());
            }
            out
        }

        fn doc_hash(&self, start: usize) -> Option<u64> {
            let before = self.leaves.partition_point(|l| l.end <= start);
            let leaf = self.leaves[..before].last()?;
            if !leaf.comment || !self.slice(leaf.start..leaf.end).starts_with("/**") {
                return None;
            }
            if !self.slice(leaf.end..start).trim().is_empty() {
                return None;
            }
            let text = self.slice(leaf.start..leaf.end);
            hash_tokens(
                text.split(|c: char| c.is_whitespace() || c == '*' || c == '/')
                    .filter(|w| !w.is_empty())
                    .map(str::as_bytes),
            )
        }

        /// The innermost declaration holding each of the (ascending) bytes asked.
        fn owners(&self, bytes: &[usize]) -> Vec<Option<usize>> {
            let decls = &self.read.declarations;
            let mut out = Vec::with_capacity(bytes.len());
            let mut stack: Vec<usize> = Vec::new();
            let mut next = 0;
            for &byte in bytes {
                while next < decls.len() && decls[next].span.start <= byte {
                    stack.push(next);
                    next += 1;
                }
                while let Some(&top) = stack.last() {
                    if decls[top].span.end <= byte {
                        stack.pop();
                    } else {
                        break;
                    }
                }
                out.push(stack.last().copied());
            }
            out
        }

        fn scope_of(&self, owner: Option<usize>) -> Scope {
            owner.map_or(Scope::Module, |at| Scope::Def(self.keys[at].clone()))
        }

        fn receiver_of(&self, u: &old::Use) -> (Receiver, Vec<Name>) {
            let name = |s: &String| Name::new(s.as_str());
            match &u.receiver {
                None => (Receiver::None, Vec::new()),
                Some(old::Receiver::This) => (Receiver::SelfType, Vec::new()),
                Some(old::Receiver::Expr) => (Receiver::Unknown, Vec::new()),
                Some(old::Receiver::Call(callee)) => {
                    (Receiver::CallResult(vec![name(callee)]), Vec::new())
                }
                Some(old::Receiver::Member(path)) => (
                    Receiver::CallResult(path.iter().map(name).collect()),
                    Vec::new(),
                ),
                Some(old::Receiver::Name(head)) => self.chain(u.at, std::slice::from_ref(head)),
                Some(old::Receiver::Path(parts)) => match parts.split_first() {
                    Some((first, rest)) if first == "this" => {
                        (Receiver::SelfType, rest.iter().map(name).collect())
                    }
                    _ => self.chain(u.at, parts),
                },
            }
        }

        /// The strings that name something, each a fact of the scope holding it.
        fn held_strings(&mut self) {
            let starts: Vec<usize> = self.read.held.iter().map(|h| h.range.start).collect();
            let owners = self.owners(&starts);
            for (index, owner) in owners.into_iter().enumerate() {
                if self.tick() {
                    return;
                }
                let held = &self.read.held[index];
                self.facts.push(Fact::HeldString(HeldString {
                    site: self.span(held.range.clone()),
                    enclosing: self.scope_of(owner),
                    text: held.text.clone(),
                    held: HeldAs::Callable,
                }));
            }
        }

        /// The reflective lookups by a name the code builds.
        fn computed_names(&mut self) {
            for call in &self.read.computed {
                self.facts.push(Fact::ComputedName {
                    site: self.span(call.range.clone()),
                    member: true,
                    class: call.class.as_deref().map(Name::new),
                    builds: false,
                    prefix: None,
                });
            }
        }

        fn locals(&mut self) {
            let mut order: Vec<usize> = (0..self.read.bindings.len()).collect();
            order.sort_by_key(|i| self.read.bindings[*i].start);
            let starts: Vec<usize> = order.iter().map(|i| self.read.bindings[*i].start).collect();
            let owners = self.owners(&starts);
            for (i, owner) in order.into_iter().zip(owners) {
                if self.tick() {
                    return;
                }
                let b = &self.read.bindings[i];
                let end = b.scope.end.max(b.start + 1);
                self.facts.push(Fact::LocalBinding(Local {
                    name: Name::new(b.name.as_str()),
                    site: self.span(b.start..end),
                    enclosing: self.scope_of(owner),
                    kind: if b.start == b.scope.start {
                        LocalKind::Parameter
                    } else {
                        LocalKind::Variable
                    },
                }));
            }
        }
    };
}

pub(super) use shared_reader_methods;
