//! Who reaches whom between files: links, users and the pointers to a target.

use diffctx_facts::facts::DefKind::{Constructor, Function, Method};

use diffctx_resolve::resolve::{Definition, EvidenceKind, Resolution};

use diffctx_resolve::vocabulary::family::Family;

use super::Cell;
use super::within;
use super::within_scope;

impl Cell {
    /// Whether a line range of `user_file` holds a resolved use of the
    /// definition called `name` at `lines` of `used_file`: the link a test has to
    /// a function it calls.
    pub(crate) fn links(
        &self,
        user_file: &str,
        user_lines: (u32, u32),
        used_file: &str,
        name: &str,
        used_lines: (u32, u32),
    ) -> bool {
        let def = self.definition_at(used_file, name, used_lines);
        def.into_iter()
            .flat_map(|def| self.landings(def))
            .any(|(file, line)| file == user_file && within(*line, user_lines))
    }

    /// The file and line of each resolved use of `def`.
    pub(super) fn landings(&self, def: &Definition) -> impl Iterator<Item = &(String, u32)> {
        self.landed.get(&def.key).into_iter().flatten()
    }

    /// The function or method of `file` that holds `line`, the outermost: the test
    /// function a use inside a test file belongs to, never a helper nested in it.
    pub(crate) fn function_at(&self, file: &str, line: u32) -> Option<&str> {
        self.defs_in(file)
            .filter(|d| matches!(d.kind, Function | Method | Constructor))
            .filter(|d| within(line, d.span.lines))
            .max_by_key(|d| d.span.lines.1 - d.span.lines.0)
            .map(|d| d.key.local.name.as_str())
    }

    /// Whether something uses the function (Java: the method) `name`, in a family whose runner
    /// takes its tests by a name or a mark; else none.
    pub(crate) fn function_used(&self, file: &str, name: &str, lines: (u32, u32)) -> Option<bool> {
        let kind = match self.family {
            Family::Go | Family::Php | Family::Python | Family::Rust | Family::TypeScript => {
                Function
            }
            Family::Java => Method,
            _ => return None,
        };
        (self.definition_at(file, name, lines))
            .filter(|def| def.kind == kind)
            .map(|def| self.landings(def).next().is_some())
    }

    /// The file and line of each resolved use of the definition called `name`
    /// at `lines` of `file`: who a test has to be, or to reach, to reach it.
    pub(crate) fn users(&self, file: &str, name: &str, lines: (u32, u32)) -> Vec<(String, u32)> {
        let def = self.definition_at(file, name, lines);
        def.into_iter()
            .flat_map(|def| self.landings(def))
            .cloned()
            .collect()
    }

    /// Whether the family's files name other files by a path they write (a
    /// `COPY`, a `source`, a kustomization's `resources`, a module's `source`),
    /// which its resolver settles from the file's own directory.
    fn points_by_path(&self) -> bool {
        matches!(
            self.family,
            Family::Config | Family::Terraform | Family::Dockerfile | Family::Shell
        )
    }

    /// The file and line of each pointer the family settled on `target`. An entry
    /// of a list (`Listed`) is no reader of the file's content.
    pub(crate) fn pointers_to(&self, target: &str) -> Vec<(String, u32)> {
        if !self.points_by_path() {
            return Vec::new();
        }
        self.head
            .bindings()
            .iter()
            .filter(|b| {
                matches!(&b.resolution, Resolution::Module { file, evidence }
                    if file.as_str() == target && evidence.kind != EvidenceKind::Listed)
                    && within_scope(&self.scope, b.file.as_str())
            })
            .map(|b| (b.file.as_str().to_string(), b.site.lines.0))
            .collect()
    }

    /// Whether the family settled a pointer written at `file:line` on a file
    /// other than `target`, or as an entry of a list, which names no content.
    pub(crate) fn points_elsewhere(&self, file: &str, line: u32, target: &str) -> bool {
        self.points_by_path()
            && self.bindings_by_file.get(file).is_some_and(|at| {
                at.iter().map(|i| &self.head.bindings()[*i]).any(|b| {
                    within(line, b.site.lines)
                        && matches!(&b.resolution, Resolution::Module { file: found, evidence }
                                if found.as_str() != target || evidence.kind == EvidenceKind::Listed)
                })
            })
    }

    /// The files whose bindings reach something in `used_file`.
    pub(crate) fn reached_from<'a>(
        &'a self,
        used_file: &'a str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        self.reaches
            .get(used_file)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }
}
