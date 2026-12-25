//! What a Python file's syntax declares: with the class and function they sit
//! in, the names a module or a class body assigns, which the fragmenter does not
//! cut. A name a module or a class body assigns (`TABLE: dict = {…}`, `valued_at:
//! Mapped[str] = …`) is declared there like a `def`, and read elsewhere.

use std::sync::Arc;

use std::sync::LazyLock;

use super::{DeclKind, Declaration};
use crate::parsers::ContentCache;
use crate::parsers::python_decls::{self, PyDeclKind};

#[derive(Debug, Default)]
pub(super) struct PythonFacts {
    pub(super) declarations: Vec<Declaration>,
}

static CACHE: LazyLock<ContentCache<Arc<PythonFacts>>> = LazyLock::new(ContentCache::new);

/// The facts of one blob, parsed once per run whoever asks first. `None`
/// when the grammar is not compiled in or the parse timed out.
pub(super) fn facts(content: &str) -> Option<Arc<PythonFacts>> {
    if let Some(hit) = CACHE.get(content) {
        return Some(hit);
    }
    let parsed = python_decls::facts(content)?;
    let declarations = parsed
        .iter()
        .map(|d| Declaration {
            name: d.name.clone(),
            kind: match d.kind {
                PyDeclKind::Function => DeclKind::Function,
                PyDeclKind::Class => DeclKind::Class,
                PyDeclKind::Assignment => DeclKind::Assignment,
            },
            lines: d.lines,
            class: d.class.clone(),
            scope: d.scope,
        })
        .collect();
    let facts = Arc::new(PythonFacts { declarations });
    CACHE.put(content, Arc::clone(&facts));
    Some(facts)
}
