//! Collect the per-file [`ModuleFacts`] — directive prologue and resolved
//! import edges (ADR-026 §1).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

use crate::ir::ModuleFacts;
use crate::ir::module::{AccessorNames, MemberInstall, ReExports, ValueRef};
use crate::resolver::ImportResolver;

/// A binding whose value is one of React's wrappers around a name (#64):
/// `const X = memo(Y)` and `export default forwardRef(Y)` render `Y`, so `X`
/// (the default) stands for `Y` as `export { Y as X }` makes it — the
/// definition of this file, or the one an import resolves `Y` to. A `Y` the
/// file neither declares nor imports from a program file gives no edge: the
/// element stays unseen. Through a `forwardRef`, `Y` is called with `ref`
/// second and its props without it, and the file marks its own `Y` for that
/// ([`ReactWrappers::forward_ref_targets`], [`crate::ir::component::RefPassing::Either`]):
/// a `Y` imported from another file has no mark, so a `forwardRef` of it
/// gives no edge.
fn wrapper_aliases(
    program: &Program,
    file: &Path,
    bindings: &HashMap<String, super::ResolvedImport>,
    out: &mut Vec<(String, PathBuf, String)>,
) {
    let wrappers = super::react_wrappers::ReactWrappers::of(program);
    let declared: HashSet<String> = super::top_level_binding_names(program)
        .into_iter()
        .collect();
    for (alias, wrapped) in wrappers.name_wrappers(program) {
        let Expression::Identifier(id) = wrapped.inner else {
            continue;
        };
        let name = id.name.as_str();
        let target = match declared.contains(name) {
            true => Some((file.to_path_buf(), name.to_string())),
            false if wrapped.call == super::react_wrappers::Wrapper::ForwardRef => None,
            false => bindings
                .get(name)
                .map(|r| (r.file.clone(), r.imported.clone())),
        };
        if let Some((from, name)) = target {
            out.push((alias, from, name));
        }
    }
}

/// The binding the module's `export default` is, which a default import of
/// it asks for (#492): a declared function or class (`DefaultExport` for an
/// anonymous function, the name the component detector gives it), a name the
/// module binds or imports, the function literal one of React's wrappers
/// holds, or a local name exported `as default`. `None` for any other value
/// (a call's result, a wrapper of a name, which [`wrapper_aliases`] reads):
/// what a default import of it renders is not seen.
fn own_default(
    program: &Program,
    file: &Path,
    bindings: &HashMap<String, super::ResolvedImport>,
) -> Option<(PathBuf, String)> {
    let here = |name: &str| (file.to_path_buf(), name.to_string());
    let named = |name: &str| match bindings.get(name) {
        Some(r) => (r.file.clone(), r.imported.clone()),
        None => here(name),
    };
    let function =
        |f: &Function| here(f.id.as_ref().map_or("DefaultExport", |id| id.name.as_str()));
    for stmt in &program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(exp) => {
                return match &exp.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => Some(function(f)),
                    ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                        c.id.as_ref().map(|id| here(id.name.as_str()))
                    }
                    ExportDefaultDeclarationKind::ArrowFunctionExpression(_) => {
                        Some(here("DefaultExport"))
                    }
                    other => {
                        let e = other.as_expression()?;
                        match super::react_wrappers::ReactWrappers::of(program).peel(e) {
                            Some(w) => match w.inner {
                                Expression::FunctionExpression(f) => Some(function(f)),
                                Expression::ArrowFunctionExpression(_) => {
                                    Some(here("DefaultExport"))
                                }
                                _ => None,
                            },
                            None => match e.get_inner_expression() {
                                Expression::Identifier(id) => Some(named(id.name.as_str())),
                                _ => None,
                            },
                        }
                    }
                };
            }
            Statement::ExportNamedDeclaration(decl) if decl.source.is_none() => {
                if let Some(spec) = decl
                    .specifiers
                    .iter()
                    .find(|s| s.exported.name() == "default")
                {
                    return Some(named(spec.local.name().as_str()));
                }
            }
            _ => {}
        }
    }
    None
}

/// Read `file`'s directive prologue and its resolved module edges.
///
/// Edges are **value** imports only: `import type { T } from "./t"` is erased
/// before the code ever runs, so it carries no runtime environment — counting
/// it would drag server-only modules into the client closure through a
/// types-only reference.
pub fn collect_module_facts(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
    smap: &crate::ir::SourceMap,
) -> ModuleFacts {
    let directives = program
        .directives
        .iter()
        .map(|d| d.expression.value.to_string())
        .collect();

    let mut imports = Vec::new();
    let mut compiled_entries = Vec::new();
    let mut push = |specifier: &str| -> Option<PathBuf> {
        let resolved = resolver.resolve(file, specifier)?;
        if !imports.contains(&resolved) {
            imports.push(resolved.clone());
        }
        if resolver.is_compiled_entry(file, specifier) && !compiled_entries.contains(&resolved) {
            compiled_entries.push(resolved.clone());
        }
        Some(resolved)
    };
    // `import { a } from "./x"; export { a }` re-exports `./x`'s `a`.
    let bindings = super::build_resolved_imports(program, file, resolver);
    let mut re_exports = ReExports::default();

    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(decl) if decl.import_kind == ImportOrExportKind::Value => {
                push(decl.source.value.as_str());
            }
            // `export { X } from "./x"` / `export * from "./x"`: a barrel
            // re-export pulls the module in exactly like an import, so it
            // carries a directive boundary the same way.
            Statement::ExportNamedDeclaration(decl)
                if decl.export_kind == ImportOrExportKind::Value =>
            {
                let from = decl.source.as_ref().map(|s| push(s.value.as_str()));
                for spec in &decl.specifiers {
                    if spec.export_kind != ImportOrExportKind::Value {
                        continue;
                    }
                    let exported = spec.exported.name().to_string();
                    let local = spec.local.name().to_string();
                    // A local binding exported under another name is that
                    // binding (`export { loud as go }`, #495).
                    let origin = match &from {
                        Some(Some(file)) => Some((file.clone(), local)),
                        Some(None) => None,
                        None => match bindings.get(&local) {
                            Some(r) => Some((r.file.clone(), r.imported.clone())),
                            None => (exported != local).then(|| (file.to_path_buf(), local)),
                        },
                    };
                    if let Some((file, imported)) = origin {
                        re_exports.named.push((exported, file, imported));
                    }
                }
            }
            Statement::ExportAllDeclaration(decl)
                if decl.export_kind == ImportOrExportKind::Value =>
            {
                let from = push(decl.source.value.as_str());
                // `export * as ns from` exports one namespace object, not names.
                if let Some(from) = from
                    && decl.exported.is_none()
                {
                    re_exports.star.push(from);
                }
            }
            _ => {}
        }
    }
    wrapper_aliases(program, file, &bindings, &mut re_exports.named);
    if !re_exports.named.iter().any(|(e, _, _)| e == "default") {
        re_exports.own_default = own_default(program, file, &bindings);
    }
    // A name the module declares is its own: never a star target's, and
    // never its default, which a default import asks for under any name.
    if !re_exports.star.is_empty() || re_exports.named.iter().any(|(e, _, _)| e == "default") {
        re_exports.declared = super::top_level_binding_names(program)
            .into_iter()
            .collect();
    }

    let mut imported: Vec<(String, PathBuf, String)> = bindings
        .into_iter()
        .map(|(local, origin)| (local, origin.file, origin.imported))
        .collect();
    imported.sort();
    // A write into a package import or a module `const` aliasing a member of
    // one (#404) counts here; one rooted at a name the file imports from
    // another file counts where that name is such an alias, which the module
    // scope knows ([`crate::engine::ModuleScope`]).
    let packages = package_imports(program, file, resolver);
    let package_imports = package_bindings(program, file, resolver);
    let package_re_exports = package_re_exports(program, file, resolver);
    let package_aliases = package_aliases(program, &packages);
    let own: Vec<String> = packages.iter().chain(&package_aliases).cloned().collect();
    let roots: Vec<String> = own
        .iter()
        .cloned()
        .chain(imported.iter().map(|(local, _, _)| local.clone()))
        .collect();
    let found = installs(program, &roots);
    let member_install = found
        .iter()
        .find(|(r, _)| r.as_ref().is_none_or(|r| own.contains(r)))
        .map(|(_, m)| m.clone());
    let import_installs = found
        .into_iter()
        .filter_map(|(r, m)| r.filter(|r| !own.contains(r)).map(|r| (r, m)))
        .collect();
    let consts = super::const_scan::scan(program, file, resolver, smap);
    ModuleFacts {
        const_uses: consts.uses,
        namespace_imports: consts.namespaces,
        opened_modules: consts.opened,
        made_consts: made_consts(program),
        directives,
        imports,
        compiled_entries,
        re_exports,
        value_refs: value_refs(program, file, resolver),
        reads: definition_reads_all(program, file, resolver),
        accessors: accessor_names(program),
        bindings: super::top_level_binding_names(program),
        member_install,
        import_installs,
        imported,
        packages,
        package_imports,
        package_re_exports,
        package_aliases,
        globals_shadowed: globals_shadowed(program),
    }
}

/// The module `const`s `program` initialises with a call of one of its own
/// top-level names, `const X = f(…)` (#422): `(X, f)`. Whether `f` is a
/// function every return of which is an object literal is the resolver's to
/// say ([`crate::ir::MadeObject`]).
fn made_consts(program: &Program) -> Vec<(String, String)> {
    let own: HashSet<String> = super::top_level_binding_names(program)
        .into_iter()
        .collect();
    let mut out = Vec::new();
    for stmt in &program.body {
        let decl = match stmt {
            Statement::VariableDeclaration(d) => d,
            Statement::ExportNamedDeclaration(exp) => match &exp.declaration {
                Some(Declaration::VariableDeclaration(d)) => d,
                _ => continue,
            },
            _ => continue,
        };
        if decl.kind != VariableDeclarationKind::Const {
            continue;
        }
        for vd in &decl.declarations {
            let BindingPattern::BindingIdentifier(id) = &vd.id else {
                continue;
            };
            let Some(Expression::CallExpression(call)) =
                vd.init.as_ref().map(|e| e.get_inner_expression())
            else {
                continue;
            };
            if let Expression::Identifier(f) = call.callee.get_inner_expression()
                && own.contains(f.name.as_str())
            {
                out.push((id.name.to_string(), f.name.to_string()));
            }
        }
    }
    out
}

/// The globals of the builtin table that model a call as handing its
/// arguments to no code, or that a receiver is read as
/// ([`crate::engine::purity::tracked_globals`], #391, #428),
/// that `program` binds anywhere — a declaration, a parameter, an import of
/// any scope — or writes into, as [`installs`] reads a write into a
/// package import (`Array.isArray = f`, `Object.assign(Array, src)`), or
/// assigns (`Array = X`): there the name may not be the language's.
fn globals_shadowed(program: &Program) -> Vec<String> {
    struct Bound<'n> {
        names: &'n [&'static str],
        found: HashSet<String>,
    }
    impl<'a> Visit<'a> for Bound<'_> {
        fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
            if self.names.contains(&it.name.as_str()) {
                self.found.insert(it.name.to_string());
            }
        }
        fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it
                && self.names.contains(&id.name.as_str())
            {
                self.found.insert(id.name.to_string());
            }
            walk::walk_simple_assignment_target(self, it);
        }
    }
    let names = crate::engine::purity::tracked_globals();
    let mut bound = Bound {
        names: &names,
        found: HashSet::new(),
    };
    bound.visit_program(program);
    let roots: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    for (root, _) in installs(program, &roots) {
        match root {
            Some(root) => {
                bound.found.insert(root);
            }
            None => bound.found.extend(roots.iter().cloned()),
        }
    }
    let mut out: Vec<String> = bound.found.into_iter().collect();
    out.sort();
    out
}

/// The writes of `program` into a receiver rooted at a name of `roots` — a
/// name it imports from a specifier the resolver maps to no file, or a
/// module `const` aliasing a member of one ([`package_aliases`], #404): the
/// one way the program shows, in plain sight, that it may make program code
/// part of a package's export ([`crate::engine::Handover`]) — the first
/// rooted at each name of
/// `roots` (`Some(root)`) and the first that may be into any receiver
/// (`None`), in source order. Every form that writes a
/// member counts — a member write (`p.x = v`, `p[k] = v`, any compound
/// operator, an update, a destructuring or `for … of` target), through
/// parentheses, TS assertions, non-null `!` and any depth of member chain —
/// except a plain `=` of a primitive literal ([`InstallScan::primitive`]),
/// under any key, which holds no function and so installs no code (#403).
/// So does a call of
/// one of the reflective writers ([`INSTALLERS`]), recognised by the callee's
/// last name on any receiver or as a bare name (`Object.assign`, `O.assign`
/// on an alias of `Object`, `assign` destructured off it), whose target — its
/// first argument, a spread there included, or the receiver of a
/// `__defineGetter__` / `__defineSetter__` — is rooted at a package import,
/// when it is passed the argument holding what it writes (the source of an
/// `assign`, the value of a `set`, the descriptor, the prototype, the
/// accessor: without it the writer writes `undefined` or throws, so
/// `location.assign(url)` and `map.set(k, v)` install nothing); a call
/// through a computed member whose key is no literal, which may be any
/// writer, whose first argument is an expression rooted at a package import
/// and which has a second (`O[k](ext, src)`); and a destructuring of
/// `Object` or `Reflect` that binds one of them under another name. A name a
/// parameter or a local binding of an enclosing function, block, `catch` or
/// loop head shadows is not the import ([`InstallScan::free`]). Not seen,
/// the documented premise: a writer called under another name
/// (`const a = Object.assign`, `Object.assign.call`, `Reflect.apply`), a
/// computed member call whose first argument is a spread (`a[e](...t)`,
/// which names no target), or a write on an alias of the import other than
/// a `const` — the module's (#404) or a scope's ([`InstallScan::scoped_body`],
/// #392) — (a `let`, a parameter, an object's member). Over the whole file,
/// module scope included, which no pass interprets.
fn installs(program: &Program, roots: &[String]) -> Vec<(Option<String>, MemberInstall)> {
    let mut scan = InstallScan {
        roots: roots.iter().map(String::as_str).collect(),
        found: Vec::new(),
        source: program.source_text,
        shadows: Vec::new(),
        aliases: Vec::new(),
        module_undefined: super::top_level_binding_names(program)
            .iter()
            .any(|n| n == "undefined")
            || binds_undefined(program),
    };
    scan.visit_program(program);
    scan.found
}

/// The reflective writers a call of which writes into its target:
/// `Object.assign`, `Object.defineProperty` / `defineProperties`,
/// `Object.setPrototypeOf`, `Reflect.set` / `defineProperty` /
/// `setPrototypeOf`, and the receiver's `__defineGetter__` /
/// `__defineSetter__`.
const INSTALLERS: &[&str] = &[
    "assign",
    "defineProperty",
    "defineProperties",
    "setPrototypeOf",
    "set",
    "__defineGetter__",
    "__defineSetter__",
];

/// A destructured property of key `key` (`None`: computed) bound to the
/// local name `local` (`None`: anything but a plain name) binds a writer of
/// [`INSTALLERS`] under another name than its own, or may.
fn aliases_installer(key: Option<&str>, local: Option<&str>) -> bool {
    match key {
        None => true,
        Some(k) => INSTALLERS.contains(&k) && local != Some(k),
    }
}

/// An import of `program` binds the name `undefined`.
fn binds_undefined(program: &Program) -> bool {
    program.body.iter().any(|stmt| {
        let Statement::ImportDeclaration(decl) = stmt else {
            return false;
        };
        decl.specifiers
            .iter()
            .flatten()
            .any(|s| s.local().name == "undefined")
    })
}

struct InstallScan<'s> {
    /// The names a write is counted into, through a member chain off one.
    roots: HashSet<&'s str>,
    /// The first write rooted at each name of `roots`, and the first that
    /// may be into any receiver (`None`), in source order.
    found: Vec<(Option<String>, MemberInstall)>,
    source: &'s str,
    /// The names each enclosing function, block, `catch` or loop head
    /// binds, outermost first: a reference to one of them is not the
    /// module's.
    shadows: Vec<HashSet<String>>,
    /// Per scope of `shadows`, the names it binds to a `const` alias of a
    /// member chain rooted at a name of `roots` (#392: a body's alias is the
    /// package's element, as a module `const` is, #404), with that root: a
    /// write through one is a write into the root.
    aliases: Vec<HashMap<String, String>>,
    /// The module binds `undefined` itself.
    module_undefined: bool,
}

impl InstallScan<'_> {
    /// `name`, read here, is the module scope's: no enclosing scope binds
    /// it. Each scope lists the names its own statements, parameters or
    /// head declare, so a `var` is seen in its block only — what it misses
    /// reads as the module's, which counts the write (fail closed).
    fn free(&self, name: &str) -> bool {
        !self.shadows.iter().any(|s| s.contains(name))
    }

    /// Run `f` in a scope binding `names`.
    fn scoped(&mut self, names: HashSet<String>, f: impl FnOnce(&mut Self)) {
        self.shadows.push(names);
        self.aliases.push(HashMap::new());
        f(self);
        self.aliases.pop();
        self.shadows.pop();
    }

    /// Run `f` in the scope of `stmts`, which binds `names`: among them,
    /// each `const` whose initializer is a member chain rooted at a root,
    /// read in that scope, or a choice one side of which is, aliases that
    /// root.
    fn scoped_body<'s, 'a: 's>(
        &mut self,
        names: HashSet<String>,
        stmts: impl IntoIterator<Item = &'s Statement<'a>>,
        f: impl FnOnce(&mut Self),
    ) {
        let mut aliases: HashMap<String, String> = HashMap::new();
        for stmt in stmts {
            let Statement::VariableDeclaration(v) = stmt else {
                continue;
            };
            if v.kind != VariableDeclarationKind::Const {
                continue;
            }
            for d in &v.declarations {
                if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init)
                    && let Some(root) = self.chain_root(init, &names, &aliases)
                {
                    aliases.insert(id.name.to_string(), root);
                }
            }
        }
        self.shadows.push(names);
        self.aliases.push(aliases);
        f(self);
        self.aliases.pop();
        self.shadows.pop();
    }

    /// The root a `const` initializer read in a scope being entered (which
    /// binds `names`, `aliases` among them) aliases: a name or a static
    /// member chain off one that is a root there.
    fn chain_root(
        &self,
        init: &Expression,
        names: &HashSet<String>,
        aliases: &HashMap<String, String>,
    ) -> Option<String> {
        match init.get_inner_expression() {
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                match aliases.get(name) {
                    Some(root) => Some(root.clone()),
                    None if names.contains(name) => None,
                    None => self.root_of(name).map(str::to_string),
                }
            }
            Expression::StaticMemberExpression(m) => self.chain_root(&m.object, names, aliases),
            // A choice may be either side, as the element reads it.
            Expression::ConditionalExpression(c) => self
                .chain_root(&c.consequent, names, aliases)
                .or_else(|| self.chain_root(&c.alternate, names, aliases)),
            Expression::LogicalExpression(l) => self
                .chain_root(&l.left, names, aliases)
                .or_else(|| self.chain_root(&l.right, names, aliases)),
            _ => None,
        }
    }

    /// The root `name`, read here, is a write into: itself when it is a
    /// root no scope shadows, the root a scope's alias of it names.
    fn root_of<'n>(&'n self, name: &'n str) -> Option<&'n str> {
        for (names, aliases) in self.shadows.iter().zip(&self.aliases).rev() {
            if let Some(root) = aliases.get(name) {
                return Some(root);
            }
            if names.contains(name) {
                return None;
            }
        }
        self.roots.contains(name).then_some(name)
    }

    /// `e` is a primitive literal, itself: a number, a string, a boolean,
    /// `null`, `undefined` (the global one), a template without
    /// substitutions or a negated number, through parentheses and TS
    /// assertions. Not a name or an expression that merely evaluates to one.
    fn primitive(&self, e: &Expression) -> bool {
        match e.get_inner_expression() {
            Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => true,
            Expression::TemplateLiteral(t) => t.expressions.is_empty(),
            Expression::UnaryExpression(u) => {
                u.operator == UnaryOperator::UnaryNegation
                    && matches!(
                        u.argument.get_inner_expression(),
                        Expression::NumericLiteral(_)
                    )
            }
            Expression::Identifier(id) => {
                id.name == "undefined" && self.free("undefined") && !self.module_undefined
            }
            _ => false,
        }
    }

    /// The name of `roots` `receiver` is rooted at: the name, the module's,
    /// or a member chain off one, through parentheses, TS assertions and
    /// non-null `!`.
    fn rooted<'e>(&'e self, receiver: &'e Expression<'e>) -> Option<&'e str> {
        match receiver.get_inner_expression() {
            Expression::Identifier(id) => self.root_of(id.name.as_str()),
            Expression::StaticMemberExpression(m) => self.rooted(&m.object),
            Expression::ComputedMemberExpression(m) => self.rooted(&m.object),
            Expression::ChainExpression(c) => c
                .expression
                .as_member_expression()
                .and_then(|m| self.rooted(m.object())),
            _ => None,
        }
    }

    /// A write into `receiver` at `span`.
    fn write(&mut self, receiver: &Expression, span: oxc_span::Span) {
        if let Some(root) = self.rooted(receiver) {
            self.record(Some(root.to_string()), span);
        }
    }

    /// A write that may be into any receiver, at `span`.
    fn note(&mut self, span: oxc_span::Span) {
        self.record(None, span);
    }

    /// The write at `span`, rooted at `root` (`None`: any), unless one so
    /// rooted came first.
    fn record(&mut self, root: Option<String>, span: oxc_span::Span) {
        if self.found.iter().any(|(r, _)| *r == root) {
            return;
        }
        let start = span.start as usize;
        let line = self.source[..start.min(self.source.len())]
            .matches('\n')
            .count()
            + 1;
        let text: String = self
            .source
            .get(start..(span.end as usize).min(self.source.len()))
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(100)
            .collect();
        self.found.push((root, MemberInstall { line, text }));
    }

    /// Every member target of a destructuring `target`, written with an
    /// unknown value.
    fn pattern(&mut self, target: &AssignmentTarget, span: oxc_span::Span) {
        match target {
            AssignmentTarget::ArrayAssignmentTarget(a) => {
                for t in a.elements.iter().flatten() {
                    self.maybe_default(t, span);
                }
                if let Some(rest) = &a.rest {
                    self.pattern(&rest.target, span);
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(o) => {
                for p in &o.properties {
                    if let AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) = p {
                        self.maybe_default(&p.binding, span);
                    }
                }
                if let Some(rest) = &o.rest {
                    self.pattern(&rest.target, span);
                }
            }
            other => {
                if let Some(m) = other.as_member_expression() {
                    self.write(m.object(), span);
                }
            }
        }
    }

    fn maybe_default(&mut self, t: &AssignmentTargetMaybeDefault, span: oxc_span::Span) {
        match t {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
                self.pattern(&d.binding, span)
            }
            other => {
                if let Some(t) = other.as_assignment_target() {
                    self.pattern(t, span);
                }
            }
        }
    }
}

/// The names `stmts` declare themselves — `var`, `let`, `const`, a function,
/// a class, a TS enum — without entering a nested block or function.
pub(crate) fn declared(stmts: &[Statement]) -> HashSet<String> {
    let mut out = HashSet::new();
    for stmt in stmts {
        match stmt {
            Statement::VariableDeclaration(v) => out.extend(declarators(v)),
            Statement::FunctionDeclaration(f) => {
                out.extend(f.id.iter().map(|i| i.name.to_string()))
            }
            Statement::ClassDeclaration(c) => out.extend(c.id.iter().map(|i| i.name.to_string())),
            Statement::TSEnumDeclaration(e) => {
                out.insert(e.id.name.to_string());
            }
            _ => {}
        }
    }
    out
}

/// Every name the declarators of `v` bind.
pub(crate) fn declarators<'v>(v: &'v VariableDeclaration<'_>) -> impl Iterator<Item = String> + 'v {
    v.declarations
        .iter()
        .flat_map(|d| d.id.get_binding_identifiers())
        .map(|i| i.name.to_string())
}

/// Every name the parameters `params` bind.
pub(crate) fn parameters(params: &FormalParameters) -> HashSet<String> {
    params
        .iter_bindings()
        .flat_map(BindingPattern::get_binding_identifiers)
        .map(|i| i.name.to_string())
        .collect()
}

/// What a call's callee names, for [`INSTALLERS`], through parentheses, TS
/// assertions and a sequence's last expression (`(0, Object.assign)`): its
/// last name — a static member's or a literal key's, or a bare name; `None`
/// for a computed member whose key is no literal, which may be any name —
/// and a member's object. `None` for any other callee.
fn callee_name<'e>(
    callee: &'e Expression<'e>,
) -> Option<(Option<&'e str>, Option<&'e Expression<'e>>)> {
    match callee.get_inner_expression() {
        Expression::Identifier(id) => Some((Some(id.name.as_str()), None)),
        Expression::SequenceExpression(s) => s.expressions.last().and_then(callee_name),
        e => {
            let m = e.as_member_expression()?;
            Some((m.static_property_name(), Some(m.object())))
        }
    }
}

impl<'a> Visit<'a> for InstallScan<'_> {
    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        match it.left.as_member_expression() {
            // A primitive literal written with `=` holds no function, under
            // any key (#403): a computed key's conversion may run code, but
            // that code is not installed there.
            Some(_) if it.operator == AssignmentOperator::Assign && self.primitive(&it.right) => {}
            Some(m) => self.write(m.object(), it.span),
            None => {
                self.pattern(&it.left, it.span);
                if let AssignmentTarget::ObjectAssignmentTarget(o) = &it.left
                    && namespace(&it.right).is_some()
                    && (o.rest.is_some()
                        || o.properties.iter().any(|p| match p {
                            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(_) => {
                                false
                            }
                            AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                                let local = p
                                    .binding
                                    .as_assignment_target()
                                    .and_then(AssignmentTarget::get_identifier_name);
                                aliases_installer(p.name.static_name().as_deref(), local)
                            }
                        }))
                {
                    self.note(it.span);
                }
            }
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
        if let Some(m) = it.argument.as_member_expression() {
            self.write(m.object(), it.span);
        }
        walk::walk_update_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        // A writer called without the argument that holds what it writes
        // writes `undefined` or throws (`location.assign(url)`,
        // `map.set(k, v)` read as `Reflect.set(t, k)`): it installs nothing.
        let valued =
            |n: usize| it.arguments.len() >= n || it.arguments.iter().any(Argument::is_spread);
        if let Some((name, receiver)) = callee_name(&it.callee)
            && valued(match name {
                Some("set" | "defineProperty") => 3,
                _ => 2,
            })
        {
            match name {
                Some("__defineGetter__" | "__defineSetter__") => {
                    if let Some(receiver) = receiver {
                        self.write(receiver, it.span);
                    }
                }
                // Another name names no writer the scan can read: a writer
                // called so is the premise's.
                Some(n) if !INSTALLERS.contains(&n) => {}
                // A computed member whose key is no literal may be any
                // writer: with an expression as its first argument and the
                // value argument, that argument is its target. A spread
                // there (`a[e](...t)`) names no target: the premise's.
                None => {
                    if let Some(target) = it.arguments.first().and_then(Argument::as_expression) {
                        self.write(target, it.span);
                    }
                }
                // A writer: its target is the first argument, a spread there
                // any.
                Some(_) => match it.arguments.first() {
                    Some(Argument::SpreadElement(_)) => self.note(it.span),
                    Some(a) => {
                        if let Some(target) = a.as_expression() {
                            self.write(target, it.span);
                        }
                    }
                    None => {}
                },
            }
        }
        walk::walk_call_expression(self, it);
    }

    // A destructuring of `Object` or `Reflect` that binds a writer under
    // another name, through a computed key or a rest: the scan, which knows
    // the writers by name, would not see its calls.
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let (BindingPattern::ObjectPattern(o), Some(init)) = (&it.id, &it.init)
            && namespace(init).is_some()
        {
            let renamed = o.rest.is_some()
                || o.properties.iter().any(|p| {
                    let value = match &p.value {
                        BindingPattern::AssignmentPattern(a) => &a.left,
                        v => v,
                    };
                    let local = match value {
                        BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                        _ => None,
                    };
                    aliases_installer(p.key.static_name().as_deref(), local)
                });
            if renamed {
                self.note(it.span);
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    // The scopes a name may be shadowed in.
    fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let mut names = parameters(&it.params);
        names.extend(it.id.iter().map(|i| i.name.to_string()));
        let stmts: &[Statement] = it.body.as_ref().map_or(&[], |b| &b.statements[..]);
        names.extend(declared(stmts));
        self.scoped_body(names, stmts, |s| walk::walk_function(s, it, flags));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let mut names = parameters(&it.params);
        names.extend(declared(&it.body.statements));
        self.scoped_body(names, &it.body.statements, |s| {
            walk::walk_arrow_function_expression(s, it)
        });
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.scoped_body(declared(&it.body), &it.body, |s| {
            walk::walk_block_statement(s, it)
        });
    }

    fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
        self.scoped_body(declared(&it.body), &it.body, |s| {
            walk::walk_static_block(s, it)
        });
    }

    fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
        let names = it
            .param
            .iter()
            .flat_map(|p| p.pattern.get_binding_identifiers())
            .map(|i| i.name.to_string())
            .collect();
        self.scoped(names, |s| walk::walk_catch_clause(s, it));
    }

    fn visit_switch_statement(&mut self, it: &SwitchStatement<'a>) {
        // The discriminant is read outside the cases' scope.
        self.visit_expression(&it.discriminant);
        let stmts: Vec<&Statement> = it.cases.iter().flat_map(|c| &c.consequent).collect();
        let mut names = HashSet::new();
        for stmt in &stmts {
            names.extend(declared(std::slice::from_ref(*stmt)));
        }
        self.scoped_body(names, stmts, |s| {
            for case in &it.cases {
                s.visit_switch_case(case);
            }
        });
    }

    fn visit_for_statement(&mut self, it: &ForStatement<'a>) {
        let names = match &it.init {
            Some(ForStatementInit::VariableDeclaration(v)) => declarators(v).collect(),
            _ => HashSet::new(),
        };
        self.scoped(names, |s| walk::walk_for_statement(s, it));
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        let names = match &it.left {
            ForStatementLeft::VariableDeclaration(v) => declarators(v).collect(),
            _ => HashSet::new(),
        };
        self.scoped(names, |s| walk::walk_for_in_statement(s, it));
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        if let Some(t) = it.left.as_assignment_target() {
            self.pattern(t, it.span);
        }
        // The head's own bindings scope the iterated expression too (its
        // TDZ) and the body.
        let names = match &it.left {
            ForStatementLeft::VariableDeclaration(v) => declarators(v).collect(),
            _ => HashSet::new(),
        };
        self.scoped(names, |s| walk::walk_for_of_statement(s, it));
    }

    // Types are erased before anything runs.
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
}

/// The module-scope `const`s of `program` that alias a package's member
/// (#404): a `const X = <chain>` (exported or not) whose initializer is
/// nothing but a chain of static members rooted at a name of `packages`, or
/// at another such alias, through parentheses and TS assertions
/// (`const Dialog = DialogPrimitive.Root`, `const Item = Dialog.Item`). `X`
/// denotes what the chain does, read once at the module's start: the
/// package's element or callee exactly as the chain written in place, under
/// the same premise and the same voiding fact ([`crate::engine::Handover`]),
/// a write into `X` counting as a write into the package import. Not
/// covered, so the program's: a `let` or `var`, a destructuring, a call
/// (`styled(X)`, `forwardRef(…)`), a conditional, a computed or optional
/// member, an alias of a name another file exports.
pub(crate) fn package_aliases(program: &Program, packages: &[String]) -> Vec<String> {
    fn rooted<'e>(e: &'e Expression<'e>) -> Option<&'e str> {
        match e.get_inner_expression() {
            Expression::Identifier(id) => Some(id.name.as_str()),
            Expression::StaticMemberExpression(m) => rooted(&m.object),
            _ => None,
        }
    }
    let mut consts: Vec<(&str, &str)> = Vec::new();
    for stmt in &program.body {
        let decl = match stmt {
            Statement::VariableDeclaration(v) => v,
            Statement::ExportNamedDeclaration(e) => match &e.declaration {
                Some(Declaration::VariableDeclaration(v)) => v,
                _ => continue,
            },
            _ => continue,
        };
        if decl.kind != VariableDeclarationKind::Const || decl.declare {
            continue;
        }
        for d in &decl.declarations {
            if let (BindingPattern::BindingIdentifier(id), Some(init)) = (&d.id, &d.init)
                && let Some(root) = rooted(init)
            {
                consts.push((id.name.as_str(), root));
            }
        }
    }
    let mut out: Vec<String> = packages.to_vec();
    let mut grown = true;
    while grown {
        grown = false;
        for (name, root) in &consts {
            if !out.iter().any(|n| n == name) && out.iter().any(|n| n == root) {
                out.push(name.to_string());
                grown = true;
            }
        }
    }
    let mut out: Vec<String> = out.into_iter().filter(|n| !packages.contains(n)).collect();
    out.sort();
    out
}

/// The local names `program` imports as values from a specifier `resolver`
/// maps to no file: a package's, a missing file's or an unmapped alias's,
/// code the analysis does not see (#389's reading of an import).
pub(crate) fn package_imports(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
) -> Vec<String> {
    let mut out: Vec<String> = package_bindings(program, file, resolver)
        .into_iter()
        .map(|(local, _, _)| local)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// [`package_imports`], each with its specifier and the name the package
/// exports it under: `default` for a default import, `*` for a namespace.
pub(crate) fn package_bindings(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for stmt in &program.body {
        let Statement::ImportDeclaration(decl) = stmt else {
            continue;
        };
        if decl.import_kind != ImportOrExportKind::Value {
            continue;
        }
        let Some(specifiers) = &decl.specifiers else {
            continue;
        };
        if resolver.resolve(file, decl.source.value.as_str()).is_some() {
            continue;
        }
        let source = decl.source.value.to_string();
        for spec in specifiers {
            let (local, exported) = match spec {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    if s.import_kind != ImportOrExportKind::Value {
                        continue;
                    }
                    (&s.local.name, s.imported.name().to_string())
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    (&s.local.name, "default".to_string())
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (&s.local.name, "*".to_string())
                }
            };
            out.push((local.to_string(), source.clone(), exported));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The names `program` re-exports straight from a specifier `resolver` maps
/// to no file: `(specifier, the name the package exports it under)`, `*`
/// for `export *` and `export * as ns` (#296).
pub(crate) fn package_re_exports(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let unresolved = |s: &str| resolver.resolve(file, s).is_none();
    for stmt in &program.body {
        match stmt {
            Statement::ExportNamedDeclaration(decl)
                if decl.export_kind == ImportOrExportKind::Value =>
            {
                let Some(source) = decl.source.as_ref().filter(|s| unresolved(&s.value)) else {
                    continue;
                };
                for spec in &decl.specifiers {
                    if spec.export_kind == ImportOrExportKind::Value {
                        out.push((source.value.to_string(), spec.local.name().to_string()));
                    }
                }
            }
            Statement::ExportAllDeclaration(decl)
                if decl.export_kind == ImportOrExportKind::Value
                    && unresolved(&decl.source.value) =>
            {
                out.push((decl.source.value.to_string(), "*".to_string()));
            }
            _ => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The member names `program` defines an accessor of, anywhere in it (#334):
/// a `get` or `set` of an object literal or a class, static or not; a
/// descriptor `Object.defineProperty`, `Reflect.defineProperty`,
/// `Object.defineProperties`, `Object.create` or `__defineGetter__` /
/// `__defineSetter__` may install one with; a `Proxy` whose handler may trap
/// `get` or `set`, which runs at a read of any name. A descriptor is an
/// accessor unless it is a literal with no `get` nor `set` member. A key no
/// constant spells may be any name. `accessor x` is left out: its getter and
/// setter only read and write the field's own storage, a data member's
/// behaviour.
///
/// Apart (#336): what may land on an object that exists before it — a
/// descriptor of every one of those calls but `Object.create`, whose
/// descriptors land on the object it creates — and a prototype the program
/// sets (`Object.setPrototypeOf`, `Reflect.setPrototypeOf`, a write of
/// `__proto__`): a literal brings its own accessors, `null` none, anything
/// else any object of the program.
///
/// Apart again (#340): the data members the program may give an object that
/// exists, `Object.prototype` included — a descriptor of any kind, a member of
/// a literal it makes a prototype, a write of a member of a value that may be
/// `Object.prototype` ([`may_be_object_prototype`]), and any member once such
/// a value goes anywhere but into a member access, a comparison or
/// `Object.create`'s prototype.
///
/// All of this follows the reflective API by its spelling (#366): `Object` and
/// `Reflect` (or a member of that name, `globalThis.Object`) read as a member
/// access's object, a comparison's or a `typeof`'s operand or a callee, and
/// their functions above read as a callee. Any other read of either —
/// an alias, a destructuring, a computed member, an argument, an export —
/// and any other read of one of those functions knows nothing: any name, any
/// prototype.
pub(crate) fn accessor_names(program: &Program) -> AccessorNames {
    let mut scan = AccessorScan {
        found: AccessorNames::scanned(),
        held: HashSet::new(),
        followed: HashSet::new(),
        called: HashSet::new(),
    };
    scan.visit_program(program);
    scan.found
}

struct AccessorScan {
    found: AccessorNames,
    /// The spans of the values that may be `Object.prototype` read where
    /// they do not escape: a member access's object, a comparison's operand,
    /// `Object.create`'s prototype.
    held: HashSet<oxc_span::Span>,
    /// The spans of the reads of `Object` or `Reflect` the scan follows: a
    /// member access's object, a comparison's or a `typeof`'s operand, a
    /// callee (#366).
    followed: HashSet<oxc_span::Span>,
    /// The spans of the callees: where a [`reflective`] function is followed.
    called: HashSet<oxc_span::Span>,
}

impl AccessorScan {
    /// `proto` (`None`: not written) is made an existing object's
    /// prototype. A literal puts its own members on that object's chain,
    /// and its own prototype's when it names one; `null` puts none; any other
    /// value may be any object of the program.
    fn prototype(&mut self, proto: Option<&Expression>) {
        match proto.map(Expression::get_inner_expression) {
            Some(Expression::NullLiteral(_)) => {}
            Some(Expression::ObjectExpression(obj)) => {
                for p in &obj.properties {
                    let p = match p {
                        ObjectPropertyKind::ObjectProperty(p) => p,
                        ObjectPropertyKind::SpreadProperty(_) => {
                            self.found.supply(None);
                            continue;
                        }
                    };
                    if p.kind != PropertyKind::Init {
                        self.found.install(key_name(&p.key).as_deref());
                    } else if !p.computed
                        && !p.shorthand
                        && !p.method
                        && key_name(&p.key).is_some_and(|k| k == "__proto__")
                    {
                        self.prototype(Some(&p.value));
                    } else {
                        self.found.supply(key_name(&p.key).as_deref());
                    }
                }
            }
            _ => self.found.reprototype(),
        }
    }

    /// `e` is read where it does not escape.
    fn hold(&mut self, e: &Expression) {
        self.held.insert(e.get_inner_expression().span());
    }

    /// `e` is read where the scan follows it, if it is `Object` or `Reflect`.
    fn follow(&mut self, e: &Expression) {
        self.followed.insert(e.get_inner_expression().span());
    }

    /// A read of `Object` or `Reflect` at `span` (`reads`): one the scan does
    /// not follow knows nothing.
    fn read(&mut self, reads: bool, span: oxc_span::Span) {
        if reads && !self.followed.contains(&span) {
            self.found.know_nothing();
        }
    }

    /// A read of a [`reflective`] function at `span` (`reads`): one that is
    /// not a callee knows nothing.
    fn read_function(&mut self, reads: bool, span: oxc_span::Span) {
        if reads && !self.called.contains(&span) {
            self.found.know_nothing();
        }
    }
}

/// The namespace of the reflective API `e` reads: the global `Object` or
/// `Reflect`, or a member of that name (`globalThis.Object`).
fn namespace(e: &Expression) -> Option<&'static str> {
    let name = match e.get_inner_expression() {
        Expression::Identifier(id) => Some(id.name.to_string()),
        Expression::StaticMemberExpression(m) => Some(m.property.name.to_string()),
        Expression::ComputedMemberExpression(m) => const_name(&m.expression),
        _ => None,
    };
    match name.as_deref() {
        Some("Object") => Some("Object"),
        Some("Reflect") => Some("Reflect"),
        _ => None,
    }
}

/// Is `member` off `object` a function of the reflective API the scan
/// follows only where it is called (#366)? `__defineGetter__` and
/// `__defineSetter__` off anything, the others off a [`namespace`].
fn reflective(object: &Expression, member: &str) -> bool {
    match member {
        "__defineGetter__" | "__defineSetter__" => true,
        "defineProperty" | "defineProperties" | "setPrototypeOf" | "getPrototypeOf" | "create" => {
            namespace(object).is_some()
        }
        _ => false,
    }
}

/// May `e` be `Object.prototype`? A read of `__proto__` off anything, a
/// call of a `getPrototypeOf`, and `prototype` off `Object`, off a
/// `constructor` read, or off a value no name spells. `Foo.prototype` is not:
/// a name other than `Object` is read as not being it, as an
/// `Object.defineProperty` is recognised by its name (#336).
fn may_be_object_prototype(e: &Expression) -> bool {
    fn named(object: &Expression, key: &str) -> bool {
        match key {
            "__proto__" => true,
            "prototype" => match object.get_inner_expression() {
                Expression::Identifier(id) => id.name == "Object",
                Expression::StaticMemberExpression(m) => {
                    matches!(m.property.name.as_str(), "Object" | "constructor")
                }
                Expression::ComputedMemberExpression(m) => const_name(&m.expression)
                    .is_none_or(|k| matches!(k.as_str(), "Object" | "constructor")),
                _ => true,
            },
            _ => false,
        }
    }
    fn member(m: &MemberExpression) -> bool {
        match m {
            MemberExpression::StaticMemberExpression(s) => named(&s.object, &s.property.name),
            MemberExpression::ComputedMemberExpression(c) => {
                const_name(&c.expression).is_some_and(|k| named(&c.object, &k))
            }
            MemberExpression::PrivateFieldExpression(_) => false,
        }
    }
    fn call(c: &CallExpression) -> bool {
        matches!(
            c.callee.get_inner_expression(),
            Expression::StaticMemberExpression(m) if m.property.name == "getPrototypeOf"
        )
    }
    match e {
        Expression::CallExpression(c) => call(c),
        Expression::ChainExpression(c) => match &c.expression {
            ChainElement::CallExpression(c) => call(c),
            other => other.as_member_expression().is_some_and(member),
        },
        other => other.as_member_expression().is_some_and(member),
    }
}

/// The member name `key` spells, the way lowering spells a read of it.
fn key_name(key: &PropertyKey) -> Option<String> {
    match key {
        PropertyKey::PrivateIdentifier(p) => Some(format!("#{}", p.name)),
        other => super::expr_lower::property_name(other),
    }
}

/// A constant string `e` is, as a member name.
fn const_name(e: &Expression) -> Option<String> {
    match e.get_inner_expression() {
        Expression::StringLiteral(s) => Some(s.value.to_string()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref())
            .map(|c| c.to_string()),
        Expression::NumericLiteral(n) if n.value >= 0.0 && n.value.fract() == 0.0 => {
            Some(format!("{}", n.value as u64))
        }
        _ => None,
    }
}

/// May the descriptor (or the handler) `e` hold a `get` or a `set`? Only a
/// literal whose members are all named, none of them those two, holds none.
fn may_hold_accessor(e: Option<&Expression>) -> bool {
    let Some(Expression::ObjectExpression(obj)) = e.map(Expression::get_inner_expression) else {
        return true;
    };
    obj.properties.iter().any(|p| match p {
        ObjectPropertyKind::SpreadProperty(_) => true,
        ObjectPropertyKind::ObjectProperty(p) => {
            key_name(&p.key).is_none_or(|k| k == "get" || k == "set")
        }
    })
}

impl<'a> Visit<'a> for AccessorScan {
    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if it.kind != PropertyKind::Init {
            self.found.define(key_name(&it.key).as_deref());
        }
        walk::walk_object_property(self, it);
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        if matches!(
            it.kind,
            MethodDefinitionKind::Get | MethodDefinitionKind::Set
        ) {
            self.found.define(key_name(&it.key).as_deref());
        }
        walk::walk_method_definition(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        let arg = |i: usize| it.arguments.get(i).and_then(Argument::as_expression);
        self.follow(&it.callee);
        self.called.insert(it.callee.get_inner_expression().span());
        if let Expression::StaticMemberExpression(m) = it.callee.get_inner_expression() {
            let on = namespace(&m.object);
            // A descriptor call's target gets the members its descriptors
            // name, which the arms below count, and no other.
            if let (Some("Object" | "Reflect"), "defineProperty" | "defineProperties") =
                (on, m.property.name.as_str())
                && let Some(target) = arg(0)
            {
                self.hold(target);
            }
            match (on, m.property.name.as_str()) {
                (Some("Object" | "Reflect"), "defineProperty") => {
                    let member = arg(1).and_then(const_name);
                    match may_hold_accessor(arg(2)) {
                        true => self.found.install(member.as_deref()),
                        false => self.found.supply(member.as_deref()),
                    }
                }
                // The descriptors are the second argument of both;
                // `Object.create`'s land on the object it creates only,
                // whose prototype it only reads.
                (Some("Object"), method @ ("defineProperties" | "create")) => {
                    if method == "create"
                        && let Some(proto) = arg(0)
                    {
                        self.hold(proto);
                    }
                    let mut add = |member: Option<&str>, accessor: bool| match (method, accessor) {
                        ("create", true) => self.found.define(member),
                        ("create", false) => {}
                        (_, true) => self.found.install(member),
                        (_, false) => self.found.supply(member),
                    };
                    match arg(1).map(Expression::get_inner_expression) {
                        Some(Expression::ObjectExpression(obj)) => {
                            for p in &obj.properties {
                                match p {
                                    ObjectPropertyKind::SpreadProperty(_) => add(None, true),
                                    ObjectPropertyKind::ObjectProperty(p) => add(
                                        key_name(&p.key).as_deref(),
                                        may_hold_accessor(Some(&p.value)),
                                    ),
                                }
                            }
                        }
                        // `Object.create(proto)` installs no member.
                        None => {}
                        Some(_) => add(None, true),
                    }
                }
                (Some("Object" | "Reflect"), "setPrototypeOf") => self.prototype(arg(1)),
                (_, "__defineGetter__" | "__defineSetter__") => {
                    self.found.install(arg(0).and_then(const_name).as_deref());
                }
                _ => {}
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let proto = match &it.left {
            AssignmentTarget::StaticMemberExpression(m) => m.property.name == "__proto__",
            AssignmentTarget::ComputedMemberExpression(m) => {
                const_name(&m.expression).is_some_and(|k| k == "__proto__")
            }
            _ => false,
        };
        if proto {
            self.prototype(Some(&it.right));
        }
        walk::walk_assignment_expression(self, it);
    }

    // A value that may be `Object.prototype` escapes wherever nothing below
    // holds it: bound, passed, stored, returned — any member may then be
    // written on it.
    fn visit_expression(&mut self, it: &Expression<'a>) {
        if may_be_object_prototype(it) && !self.held.contains(&it.span()) {
            self.found.supply(None);
        }
        walk::walk_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.hold(&it.object);
        self.follow(&it.object);
        let member = it.property.name.as_str();
        self.read(matches!(member, "Object" | "Reflect"), it.span);
        self.read_function(reflective(&it.object, member), it.span);
        walk::walk_static_member_expression(self, it);
    }

    // `Object[k]` may be any of its functions, and the calls above are only
    // followed under a static name.
    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        self.hold(&it.object);
        if let Some(member) = const_name(&it.expression) {
            self.follow(&it.object);
            if reflective(&it.object, &member) {
                self.found.know_nothing();
            }
            self.read(matches!(member.as_str(), "Object" | "Reflect"), it.span);
        }
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.read(matches!(it.name.as_str(), "Object" | "Reflect"), it.span);
    }

    fn visit_binary_expression(&mut self, it: &BinaryExpression<'a>) {
        if it.operator.is_equality()
            || matches!(it.operator, BinaryOperator::Instanceof | BinaryOperator::In)
        {
            self.hold(&it.left);
            self.hold(&it.right);
            self.follow(&it.left);
            self.follow(&it.right);
        }
        walk::walk_binary_expression(self, it);
    }

    fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
        if it.operator == UnaryOperator::Typeof {
            self.follow(&it.argument);
        }
        walk::walk_unary_expression(self, it);
    }

    // Types are erased before anything runs: `x: Object` reads nothing.
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
    fn visit_ts_type_parameter_declaration(&mut self, _it: &TSTypeParameterDeclaration<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_class_implements(&mut self, _it: &TSClassImplements<'a>) {}

    // Every place a member is written: an assignment, an update, a
    // destructuring target, a `for … of` head.
    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        if let Some(m) = it.as_member_expression()
            && may_be_object_prototype(m.object().get_inner_expression())
        {
            let member = match m {
                MemberExpression::StaticMemberExpression(s) => Some(s.property.name.to_string()),
                MemberExpression::ComputedMemberExpression(c) => const_name(&c.expression),
                MemberExpression::PrivateFieldExpression(p) => Some(format!("#{}", p.field.name)),
            };
            self.found.supply(member.as_deref());
        }
        walk::walk_simple_assignment_target(self, it);
    }

    // `const { prototype: p } = Object` binds what may be `Object.prototype`.
    fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
        if key_name(&it.key).is_some_and(|k| k == "prototype" || k == "__proto__") {
            self.found.supply(None);
        }
        walk::walk_binding_property(self, it);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        it: &AssignmentTargetPropertyProperty<'a>,
    ) {
        if key_name(&it.name).is_some_and(|k| k == "prototype" || k == "__proto__") {
            self.found.supply(None);
        }
        walk::walk_assignment_target_property_property(self, it);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        it: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        if matches!(it.binding.name.as_str(), "prototype" | "__proto__") {
            self.found.supply(None);
        }
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        self.follow(&it.callee);
        if let Expression::Identifier(id) = it.callee.get_inner_expression()
            && id.name == "Proxy"
            && may_hold_accessor(it.arguments.get(1).and_then(Argument::as_expression))
        {
            self.found.define(None);
        }
        walk::walk_new_expression(self, it);
    }
}

/// The definitions `program` reads as a value (#313): every identifier read
/// outside a JSX element's tag, an `export` clause and a type, resolved to
/// this file's own top-level name or through an import; a default or
/// namespace import, and a dynamic `import()` of a file, stand for any
/// definition of that file; a direct `eval` reads every top-level name and
/// import of the module. A name bound nowhere at the top level and
/// imported from no analyzed file names no definition of the program.
fn value_refs(program: &Program, file: &Path, resolver: &dyn ImportResolver) -> Vec<ValueRef> {
    definition_reads(program, file, resolver, Reads::Values)
}

/// Every read of a definition in `program`, once per occurrence: a call
/// naming it, an element's tag, an alias, a member, an argument (#296).
fn definition_reads_all(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
) -> Vec<ValueRef> {
    definition_reads(program, file, resolver, Reads::Every)
}

#[derive(Clone, Copy, PartialEq)]
enum Reads {
    /// The definitions read but as an element's tag ([`value_refs`]).
    Values,
    /// Every read, each occurrence ([`definition_reads_all`]).
    Every,
}

fn definition_reads(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
    reads: Reads,
) -> Vec<ValueRef> {
    let mut bindings: HashMap<String, ValueRef> = HashMap::new();
    for name in super::top_level_binding_names(program) {
        bindings.insert(name.clone(), ValueRef::Named(file.to_path_buf(), name));
    }
    for stmt in &program.body {
        let Statement::ImportDeclaration(decl) = stmt else {
            continue;
        };
        let Some(from) = resolver.resolve(file, decl.source.value.as_str()) else {
            continue;
        };
        for spec in decl.specifiers.iter().flatten() {
            let (local, r) = match spec {
                ImportDeclarationSpecifier::ImportSpecifier(s) => (
                    s.local.name.to_string(),
                    ValueRef::Named(from.clone(), s.imported.name().to_string()),
                ),
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => (
                    s.local.name.to_string(),
                    match reads {
                        Reads::Values => ValueRef::File(from.clone()),
                        Reads::Every => ValueRef::Named(from.clone(), "default".to_string()),
                    },
                ),
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (s.local.name.to_string(), ValueRef::File(from.clone()))
                }
            };
            bindings.insert(local, r);
        }
    }
    let mut scan = ValueScan {
        bindings: &bindings,
        file,
        resolver,
        reads,
        found: Vec::new(),
    };
    scan.visit_program(program);
    let mut found = scan.found;
    found.sort_by_cached_key(|r| format!("{r:?}"));
    if reads == Reads::Values {
        found.dedup();
    }
    found
}

struct ValueScan<'r> {
    bindings: &'r HashMap<String, ValueRef>,
    file: &'r Path,
    resolver: &'r dyn ImportResolver,
    reads: Reads,
    found: Vec<ValueRef>,
}

impl<'a> Visit<'a> for ValueScan<'_> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if let Some(r) = self.bindings.get(it.name.as_str()) {
            self.found.push(r.clone());
        }
    }

    // `<C/>`: the element tree places it. A member tag (`<parts.C/>`) reads
    // its object.
    fn visit_jsx_element_name(&mut self, it: &JSXElementName<'a>) {
        if self.reads == Reads::Every || !matches!(it, JSXElementName::IdentifierReference(_)) {
            walk::walk_jsx_element_name(self, it);
        }
    }

    // An export hands the name to importers, whose reads are theirs.
    fn visit_export_specifier(&mut self, _it: &ExportSpecifier<'a>) {}

    fn visit_export_default_declaration_kind(&mut self, it: &ExportDefaultDeclarationKind<'a>) {
        if !matches!(it, ExportDefaultDeclarationKind::Identifier(_)) {
            walk::walk_export_default_declaration_kind(self, it);
        }
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.source
            && let Some(from) = self.resolver.resolve(self.file, s.value.as_str())
        {
            self.found.push(ValueRef::File(from));
        }
        walk::walk_import_expression(self, it);
    }

    // `export * as ns from "./x"` and `require("./x")` hand on the whole of
    // `x`, as a namespace import does.
    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if self.reads == Reads::Every
            && it.exported.is_some()
            && let Some(from) = self.resolver.resolve(self.file, it.source.value.as_str())
        {
            self.found.push(ValueRef::File(from));
        }
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if is_direct_eval(it, self.bindings) {
            self.found.extend(self.bindings.values().cloned());
        }
        if self.reads == Reads::Every
            && matches!(&it.callee, Expression::Identifier(id) if id.name == "require")
            && let Some(Argument::StringLiteral(s)) = it.arguments.first()
            && let Some(from) = self.resolver.resolve(self.file, s.value.as_str())
        {
            self.found.push(ValueRef::File(from));
        }
        walk::walk_call_expression(self, it);
    }

    // Types are erased before anything runs.
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
}

/// A direct `eval(…)` runs code that may read any binding visible where it
/// stands, the module's own and its imports (#501): a callee that is the
/// global `eval`, called without `?.`.
fn is_direct_eval(call: &CallExpression, bindings: &HashMap<String, ValueRef>) -> bool {
    !call.optional
        && matches!(call.callee.get_inner_expression(), Expression::Identifier(id)
            if id.name == "eval" && !bindings.contains_key("eval"))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolver::ImportResolver;
    use std::path::PathBuf;

    /// Resolves any specifier starting with `.` to `/root/<name>.tsx`.
    struct FakeResolver;
    impl ImportResolver for FakeResolver {
        fn resolve(&self, _from: &Path, specifier: &str) -> Option<PathBuf> {
            specifier
                .strip_prefix("./")
                .map(|n| PathBuf::from(format!("/root/{n}.tsx")))
        }
    }

    fn facts_of(source: &str) -> ModuleFacts {
        use oxc_allocator::Allocator;
        use oxc_parser::Parser as OxcParser;
        use oxc_span::SourceType;
        let alloc = Allocator::default();
        let ret = OxcParser::new(&alloc, source, SourceType::tsx()).parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        collect_module_facts(
            &ret.program,
            Path::new("/root/a.tsx"),
            &FakeResolver,
            &crate::ir::SourceMap::empty(),
        )
    }

    /// The write into a package import that makes no import read as the
    /// package's (#394), narrowed to what may install program code (#403):
    /// a primitive literal does not, a writer is known by its name, and a
    /// name a scope rebinds is not the import.
    #[test]
    fn a_write_into_a_package_import_counts_unless_it_cannot_install_code() {
        let counts = |src: &str| {
            facts_of(&format!("import ext from 'ext';\n{src}"))
                .member_install
                .is_some()
        };
        for src in [
            "ext.hook = (f) => f();",
            "ext.hook = f;",
            "const v = true; ext.flag = v;",
            "ext.flag = c ? 1 : 2;",
            "ext.flag = +1;",
            "ext.t = `${x}`;",
            "ext.n += 1;",
            "ext.n ||= 1;",
            "ext.n++;",
            "ext[k] = f;",
            "({ a: ext.hook } = o);",
            "for (ext.hook of fs);",
            "Object.assign(ext, { hook: f });",
            "Object.assign(...args);",
            "(0, Object.assign)(ext, src);",
            "const { assign } = Object; assign(ext, { hook: f });",
            "const { assign: merge } = Object; merge(other, src);",
            "let merge; ({ assign: merge } = Object);",
            "const { ...all } = Reflect;",
            "const O = Object; O.assign(ext.inner, { hook: f });",
            "Reflect.set(ext, 'hook', f);",
            "const O = Object; O[k](ext, { hook: f });",
            "handlers[k](ext.inner, f, g);",
            "O[k](ext, ...rest);",
            "Object.defineProperty(ext, 'hook', { value: f });",
            "Object.setPrototypeOf(ext, proto);",
            "ext.__defineGetter__('hook', () => f);",
            "function g() { { const ext = {}; } ext.hook = f; }",
            "function g(e) { ext.hook = e; }",
            "switch (ext) { case 1: let ext = {}; } ext.hook = f;",
            "function g() { const undefined = f; ext.u = undefined; }",
        ] {
            assert!(counts(src), "{src}");
        }
        for src in [
            "ext.flag = true;",
            "ext.n = 0;",
            "ext.m = -1;",
            "ext.s = 'x';",
            "ext.t = `x`;",
            "ext.z = null;",
            "ext.u = undefined;",
            "ext['flag'] = (false as any);",
            "ext[FLAG] = true;",
            "ext.inner.depth = 10;",
            "this.console[method](...args); a[e](...t);",
            "handlers[k](local, f);",
            "O[k](ext);",
            "O['assign'](other, src);",
            "const xs = [String, Object]; f(() => Object); g(x instanceof Object);",
            "const { assign } = Object; const { set } = Reflect;",
            "window.location.assign(ext.url);",
            "map.set(ext.key, 1);",
            "function g(ext) { ext.hook = f; }",
            "[1].forEach((ext) => { ext.hook = f; });",
            "try {} catch (ext) { ext.hook = f; }",
            "for (const ext of xs) ext.hook = f;",
            "for (let ext = {}; ; ) ext.hook = f;",
            "{ const ext = {}; ext.hook = f; }",
            "function g() { ext.hook = f; var ext = {}; }",
            "class K { m(ext) { ext.hook = f; } }",
            "const h = function ext() { ext.hook = f; };",
            "switch (x) { case 1: let ext = {}; ext.hook = f; }",
        ] {
            assert!(!counts(src), "{src}");
        }
    }

    /// A module `const` whose initializer is nothing but a static member
    /// chain rooted at a package import, or at such an alias, aliases a
    /// package's member (#404); nothing else does.
    #[test]
    fn a_module_const_of_a_package_chain_aliases_it() {
        let f = facts_of(
            r#"
            import * as P from "pkg";
            import { Root } from "pkg2";
            import { Local } from "./local";
            export const A = P.Dialog.Root;
            const B = (A as any).Item;
            const C = Root;
            const D = (P.X!);
            let E = P.Y;
            var F = P.Z;
            const G = styled(P.Box);
            const H = c ? P.A : P.B;
            const I = P["Computed"];
            const J = Local.Part;
            const { K } = P;
            const L = P?.Opt;
            function f() { const M = P.Inner; }
        "#,
        );
        assert_eq!(f.package_aliases, ["A", "B", "C", "D"]);
    }

    /// A write into a module `const` alias of a package's member is a write
    /// into the package import (#404); one into a name imported from another
    /// file is recorded for the module scope to judge.
    #[test]
    fn a_write_into_an_alias_counts() {
        let f = facts_of("import * as P from 'pkg';\nconst A = P.Root;\n(A as any).hook = f;");
        assert!(f.member_install.is_some());
        let f = facts_of("import * as P from 'pkg';\nlet A = P.Root;\n(A as any).hook = f;");
        assert!(f.member_install.is_none());
        // A body's `const` alias is the package's element too (#392), so a
        // write through it counts, in its scope; a binding of another
        // scope, a `let`, or a shadowed root aliases nothing.
        for src in [
            "function App() { const D = P.Root; D.hook = f; }",
            "function App() { const N = P; const D = N.Root; (D as any).hook = f; }",
            "function App() { const D = P.Root; return () => { D.hook = f; }; }",
            "function App() { switch (x) { case 1: const D = P.Root; D.hook = f; } }",
            "function App(p) { const D = p.c ? P.Root : 'div'; D.hook = f; }",
        ] {
            let f = facts_of(&format!("import * as P from 'pkg';\n{src}"));
            assert!(f.member_install.is_some(), "{src}");
        }
        for src in [
            "function App() { let D = P.Root; D.hook = f; }",
            "function App() { { const D = P.Root; } D.hook = f; }",
            "function App(P) { const D = P.Root; D.hook = f; }",
            "function App() { const P = {}; const D = P.Root; D.hook = f; }",
            "function App() { const D = P.Root; function g(D) { D.hook = f; } }",
        ] {
            let f = facts_of(&format!("import * as P from 'pkg';\n{src}"));
            assert!(f.member_install.is_none(), "{src}");
        }
        let f = facts_of("import { A } from './a';\n(A as any).Close = Local;");
        assert!(f.member_install.is_none());
        assert_eq!(
            f.import_installs
                .iter()
                .map(|(r, _)| r.as_str())
                .collect::<Vec<_>>(),
            ["A"]
        );
    }

    /// The globals an inert builtin is called off (`Array`, #391) that a
    /// file binds anywhere or writes into.
    #[test]
    fn a_bound_or_written_global_is_shadowed() {
        for src in [
            "const Array = { isArray: (f) => f() };",
            "function g(Array) { return Array.isArray(x); }",
            "import { Array } from 'effect';",
            "try {} catch (Array) {}",
            "(Array as any).isArray = (f) => f();",
            "Object.assign(Array, { isArray: f });",
            "Array = Other;",
        ] {
            assert_eq!(facts_of(src).globals_shadowed, ["Array"], "{src}");
        }
        for src in [
            "Array.isArray(x);",
            "const a = Array.from(xs);",
            "(Array as any).flag = true;",
        ] {
            assert!(facts_of(src).globals_shadowed.is_empty(), "{src}");
        }
        // A receiver's global (#428), in one scan with the others.
        assert_eq!(
            facts_of("String.prototype.replace = f; const Array = 1;").globals_shadowed,
            ["Array", "String"]
        );
        assert_eq!(
            facts_of("Object.assign(Object.prototype, src);").globals_shadowed,
            ["Object"]
        );
    }

    /// The names spelled, and whether any name may be an accessor's.
    fn accessors_of(source: &str) -> (Vec<String>, bool) {
        let f = facts_of(source);
        let (names, any) = f.accessors.names();
        (names.map(str::to_string).collect(), any)
    }

    #[test]
    fn every_accessor_spelling_defines_its_name() {
        let (names, any) = accessors_of(
            r#"
            const o = { get a() { return 1; }, set b(v) {}, c: 1, d() {} };
            class K { get e() { return 1; } static set f(v) {} get #g() { return 1; } h() {} accessor i = 1; }
            Object.defineProperty(o, "j", { get() { return 1; } });
            Object.defineProperty(o, "k", { value: 1, writable: true });
            Reflect.defineProperty(o, "l", descriptor);
            Object.defineProperties(o, { m: { get: () => 1 }, n: { value: 2 } });
            Object.create(null, { p: { set(v) {} } });
            o.__defineGetter__("q", () => 1);
        "#,
        );
        assert_eq!(names, ["#g", "a", "b", "e", "f", "j", "l", "m", "p", "q"]);
        assert!(!any);
    }

    #[test]
    fn an_accessor_no_constant_names_may_be_any() {
        for src in [
            "const o = { get [k]() { return 1; } };",
            "class K { set [k](v) {} }",
            "Object.defineProperty(o, k, { get() { return 1; } });",
            "Object.defineProperties(o, props);",
            "const p = new Proxy(t, { get: () => 1 });",
            "const p = new Proxy(t, handler);",
        ] {
            assert!(accessors_of(src).1, "{src}");
        }
        let (names, any) = accessors_of("const p = new Proxy(t, { apply: () => 1 });");
        assert!(names.is_empty() && !any);
    }

    /// What a read off a plain object React builds may run (#336): only an
    /// accessor a descriptor installs, or the accessors of a prototype the
    /// program sets.
    #[test]
    fn a_plain_object_reads_only_installed_accessors() {
        use crate::ir::module::AccessKey;
        let off_plain = |src: &str, name: &str| {
            facts_of(src)
                .accessors
                .may_run_off_plain(AccessKey::Named(name))
        };
        // A literal's, a class's, a `Proxy`'s and `Object.create`'s land on
        // another object.
        for src in [
            "const o = { get p() { return 1; } };",
            "class K { get p() { return 1; } }",
            "const t = new Proxy({}, { get: () => ({}) });",
            "Object.create(null, { p: { get: () => 1 } });",
            "Object.setPrototypeOf(o, null); o.__proto__ = { q: 1 };",
        ] {
            assert!(!off_plain(src, "p"), "{src}");
        }
        // A descriptor may install on `Object.prototype` or the object.
        for src in [
            "Object.defineProperty(Object.prototype, \"p\", { get: () => ({}) });",
            "Reflect.defineProperty(t, \"p\", d);",
            "Object.defineProperties(t, { p: { get: () => 1 } });",
            "t.__defineGetter__(\"p\", () => 1);",
            "Object.defineProperty(t, k, { get: () => 1 });",
            "Object.setPrototypeOf(o, { get p() { return 1; } });",
            "o.__proto__ = { __proto__: { set p(v) {} } };",
        ] {
            assert!(off_plain(src, "p"), "{src}");
        }
        assert!(!off_plain(
            "Object.defineProperty(t, \"q\", { get: () => 1 });",
            "p"
        ));
        // A prototype that may be any object brings every accessor.
        let proxy = "const t = new Proxy({}, { get: () => ({}) });";
        for set in ["Object.setPrototypeOf(o, t);", "o[\"__proto__\"] = t;"] {
            assert!(off_plain(&format!("{proxy}\n{set}"), "p"), "{set}");
        }
    }

    /// What a literal that does not hold `f` may read there (#340): only a
    /// member `Object.prototype` holds or one the program may supply to an
    /// object that exists, as data or as an accessor.
    #[test]
    fn a_literal_inherits_only_what_the_program_may_supply() {
        use crate::ir::module::AccessKey;
        let inherits = |src: &str, name: &str| {
            facts_of(src)
                .accessors
                .literal_may_inherit(AccessKey::Named(name))
        };
        for src in [
            "const o = { a: 1 }; o.f = 2;",
            "Foo.prototype.f = () => 1;",
            "window.HTMLElement.prototype.f = () => {};",
            "jest.spyOn(HTMLElement.prototype, 'f');",
            "Object.prototype.hasOwnProperty.call(o, 'f');",
            "const c = Object.getPrototypeOf(o) === Object.prototype;",
            "const k = Object.create(Object.getPrototypeOf(o));",
            "Object.defineProperty(t, \"g\", { value: 1 });",
            "Object.defineProperty(Object.prototype, \"g\", { get: () => 1 });",
            "class K { f() {} get g() { return 1; } }",
            "const { [k]: v } = obj;",
        ] {
            assert!(!inherits(src, "f"), "{src}");
        }
        for name in ["toString", "valueOf", "constructor", "__proto__"] {
            assert!(inherits("", name), "{name}");
        }
        for src in [
            "Object.prototype.f = () => 1;",
            "Object.prototype[\"f\"] = 1;",
            "Object.prototype[k] = 1;",
            "o.__proto__.f = 1;",
            "Object.getPrototypeOf(o).f = 1;",
            "o.constructor.prototype.f = 1;",
            "globalThis.Object.prototype.f++;",
            "({ a: Object.prototype.f } = x);",
            "const p = Object.prototype; p.f = 1;",
            "Object.assign(Object.prototype, { f: 1 });",
            "const { prototype } = Object;",
            "Object.defineProperty(t, \"f\", { value: 1 });",
            "Object.defineProperty(t, k, { value: 1 });",
            "Object.defineProperties(t, { f: { value: 1 } });",
            "Object.defineProperty(Object.prototype, \"f\", { get: () => 1 });",
            "Object.setPrototypeOf(o, { f: 1 });",
            "o.__proto__ = { f() {} };",
            "Object.setPrototypeOf(o, p);",
        ] {
            assert!(inherits(src, "f"), "{src}");
        }
        // Names no scan built know nothing of the program.
        assert!(
            crate::ir::module::AccessorNames::default().literal_may_inherit(AccessKey::Named("f"))
        );
    }

    /// The reflective API is followed where it is spelled (#366): any other
    /// read of `Object`, `Reflect` or one of their functions may supply any
    /// name, install any accessor and set any prototype.
    #[test]
    fn a_reflective_read_the_scan_does_not_follow_knows_nothing() {
        use crate::ir::module::AccessKey;
        let knows_nothing = |src: &str| {
            let a = facts_of(src).accessors;
            a.literal_may_inherit(AccessKey::Named("f"))
                && a.may_run_off_plain(AccessKey::Named("f"))
                && a.may_run(AccessKey::Named("f"))
        };
        for src in [
            "const O = Object;",
            "const { defineProperty } = Object;",
            "const { setPrototypeOf: s } = Reflect;",
            "Object[k].f = 1;",
            "Object[\"defineProperty\"](o, \"g\", d);",
            "f(Object);",
            "function g(O = Object) {}",
            "export { Object };",
            "const o = { Object };",
            "const d = Object.defineProperty;",
            "const s = globalThis.Reflect.setPrototypeOf;",
            "Object.defineProperty.call(null, o, \"g\", d);",
            "(0, Object.defineProperties)(o, ds);",
            "const g = o.__defineGetter__;",
            "const R = window.Reflect;",
            "f(Object.getPrototypeOf);",
        ] {
            assert!(knows_nothing(src), "{src}");
        }
        for src in [
            "Object.keys(o); Object.entries(o).map(f); Object.assign(t, s);",
            "Object.freeze(o); Object.fromEntries(xs); Object.values(o);",
            "Object.prototype.hasOwnProperty.call(o, 'g');",
            "const c = x instanceof Object || x.constructor === Object;",
            "const t = typeof Object; const o = new Object(); const b = Object(x);",
            "Object.defineProperty(o, \"g\", { value: 1 }); Reflect.has(o, 'g');",
            "Object.getPrototypeOf(o) === Object.prototype;",
            "const o: Object = {}; function h<T extends Object>(x: T): Object { return x as Object; }",
            "interface I extends Object {} type T = typeof Object; class K implements Object {}",
            "globalThis.Object.keys(o);",
        ] {
            assert!(!knows_nothing(src), "{src}");
        }
        // Followed where it is called through a member of the global.
        assert!(
            facts_of("globalThis.Object.defineProperty(o, \"f\", { get: () => 1 });")
                .accessors
                .may_run_off_plain(AccessKey::Named("f"))
        );
    }

    #[test]
    fn reads_the_directive_prologue() {
        let f = facts_of("'use client';\nexport const A = 1;");
        assert_eq!(f.directives, vec!["use client".to_string()]);
        assert!(f.has_directive("use client"));
    }

    #[test]
    fn double_quotes_and_multiple_directives() {
        let f = facts_of("\"use strict\";\n\"use client\";\nexport const A = 1;");
        assert_eq!(f.directives, vec!["use strict", "use client"]);
    }

    #[test]
    fn a_string_after_real_code_is_not_a_directive() {
        // oxc ends the prologue at the first non-string statement; a stray
        // string expression below it must not read as `"use client"`.
        let f = facts_of("export const A = 1;\n'use client';");
        assert!(f.directives.is_empty());
        assert!(!f.has_directive("use client"));
    }

    #[test]
    fn collects_value_imports_and_re_exports() {
        let f = facts_of(
            r#"
            import { a } from "./a";
            import "./side-effect";
            import def from "./def";
            export { z } from "./z";
            export * from "./star";
            import { pkg } from "some-package";
        "#,
        );
        let names: Vec<String> = f
            .imports
            .iter()
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a", "side-effect", "def", "z", "star"]);
    }

    #[test]
    fn type_only_edges_are_not_runtime_edges() {
        let f = facts_of(
            r#"
            import type { T } from "./types";
            export type { U } from "./more-types";
            import { real } from "./real";
        "#,
        );
        let names: Vec<String> = f
            .imports
            .iter()
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["real"]);
    }

    #[test]
    fn collects_the_re_exports_a_barrel_is_made_of() {
        let f = facts_of(
            r#"
            import { useA } from "./a";
            export { useA as useAA };
            export { useB, default as useC } from "./b";
            export * from "./star";
            export * as ns from "./ns";
            export { useP } from "some-package";
            export function local() {}
        "#,
        );
        let r = &f.re_exports;
        let at = |n: &str| PathBuf::from(format!("/root/{n}.tsx"));
        assert_eq!(
            r.named,
            vec![
                ("useAA".to_string(), at("a"), "useA".to_string()),
                ("useB".to_string(), at("b"), "useB".to_string()),
                ("useC".to_string(), at("b"), "default".to_string()),
            ]
        );
        assert_eq!(
            r.star,
            vec![at("star")],
            "a namespace re-export is not a star"
        );
        assert!(r.declared.contains("local"));
    }

    /// A React wrapper around a name stands for that name (#64): the file's
    /// own definition, or the one its import resolves; a package's name, a
    /// function literal and a `forwardRef` of an imported name (the other
    /// file has no mark of how `ref` reaches it) give no edge. A forwarded
    /// default records the module's own names, which are never its default.
    #[test]
    fn a_wrapper_of_a_name_is_a_re_export_of_it() {
        let f = facts_of(
            r#"
            import { memo, forwardRef } from "react";
            import { Row } from "./row";
            import { Pkg } from "some-package";
            function Cell() { return null; }
            export const MemoCell = memo(Cell);
            const FwdCell = memo(forwardRef(Cell));
            const MemoRow = memo(forwardRef(Row));
            const MemoPkg = memo(Pkg);
            const Inline = memo(() => null);
            export default memo(Row);
        "#,
        );
        let r = &f.re_exports;
        let at = |n: &str| PathBuf::from(format!("/root/{n}.tsx"));
        assert_eq!(
            r.named,
            vec![
                ("MemoCell".to_string(), at("a"), "Cell".to_string()),
                ("FwdCell".to_string(), at("a"), "Cell".to_string()),
                ("default".to_string(), at("row"), "Row".to_string()),
            ]
        );
        assert!(r.declared.contains("Cell") && r.declared.contains("MemoPkg"));
    }

    /// #494: a module's own `export default` is the binding it names, which a
    /// default import asks for; a call's result names none, and a wrapper of
    /// a name stays a forwarded edge.
    #[test]
    fn the_default_export_is_the_binding_it_names() {
        let default = |src: &str| -> Vec<(PathBuf, String)> {
            facts_of(src).re_exports.own_default.into_iter().collect()
        };
        let at = |n: &str, name: &str| vec![(PathBuf::from(format!("/root/{n}.tsx")), name.into())];
        assert_eq!(
            default("export default function Page() { return null; }"),
            at("a", "Page")
        );
        assert_eq!(
            default("export default () => null;"),
            at("a", "DefaultExport")
        );
        assert_eq!(
            default("function Loud2() { return null; }\nexport default Loud2;"),
            at("a", "Loud2")
        );
        assert_eq!(
            default(
                "import { memo } from 'react';\nexport default memo(function Card() { return null; });"
            ),
            at("a", "Card")
        );
        // A local binding exported `as default` is a named edge (#495).
        let local = facts_of("const Row = () => null;\nexport { Row as default };").re_exports;
        assert_eq!(local.own_default, None);
        assert_eq!(
            local.named,
            vec![(
                "default".to_string(),
                PathBuf::from("/root/a.tsx"),
                "Row".to_string()
            )]
        );
        assert_eq!(
            default("import { Row } from './row';\nexport default Row;"),
            at("row", "Row")
        );
        assert!(default("export default connect(x)(Y);").is_empty());
        let wrapped = facts_of(
            "import { memo } from 'react';\nfunction Row() { return null; }\nexport default memo(Row);",
        );
        assert_eq!(wrapped.re_exports.own_default, None);
        assert!(
            wrapped
                .re_exports
                .named
                .iter()
                .any(|(e, _, n)| e == "default" && n == "Row")
        );
    }

    #[test]
    fn edges_are_deduped_in_first_seen_order() {
        let f = facts_of("import { a } from \"./x\";\nimport { b } from \"./x\";");
        assert_eq!(f.imports.len(), 1);
    }

    /// A package import keeps where it comes from: the specifier and the
    /// name the package exports it under (#499). A program file's does not
    /// count, nor a type.
    #[test]
    fn a_package_import_keeps_its_specifier_and_exported_name() {
        let f = facts_of(
            "import useSWR, { mutate as m, type Key } from \"swr\";\n\
             import * as S from \"swr/infinite\";\n\
             import { mutate } from \"./x\";",
        );
        let own = |l: &str, s: &str, n: &str| (l.to_string(), s.to_string(), n.to_string());
        assert_eq!(
            f.package_imports,
            vec![
                own("S", "swr/infinite", "*"),
                own("m", "swr", "mutate"),
                own("useSWR", "swr", "default"),
            ]
        );
        assert_eq!(f.packages, vec!["S", "m", "useSWR"]);
    }

    /// A re-export straight from a package keeps the specifier and the name
    /// the package exports it under; one from a file of the program is not
    /// a package's (#296).
    #[test]
    fn a_package_re_export_keeps_its_specifier_and_exported_name() {
        let f = facts_of(
            "export { SWRConfig as Config, type Key } from \"swr\";\n\
             export * from \"@tanstack/react-query\";\n\
             export { x } from \"./x\";",
        );
        let own = |s: &str, n: &str| (s.to_string(), n.to_string());
        assert_eq!(
            f.package_re_exports,
            vec![own("@tanstack/react-query", "*"), own("swr", "SWRConfig")]
        );
        assert!(f.package_imports.is_empty());
    }

    /// Every read of a definition counts, once per occurrence, whatever its
    /// position; an export clause and a type read nothing (#296).
    #[test]
    fn every_read_of_a_definition_counts_once_per_occurrence() {
        let named = |file: &str, name: &str| ValueRef::Named(PathBuf::from(file), name.to_string());
        let reads = |src: &str| -> usize {
            let own = named("/root/a.tsx", "useH");
            facts_of(&format!("function useH(o?: boolean) {{}}\n{src}"))
                .reads
                .iter()
                .filter(|r| **r == own)
                .count()
        };
        for (src, n) in [
            ("useH(); useH(true);", 2),
            ("const useAlias = useH; useAlias(true);", 1),
            ("useH.call(null, true);", 1),
            ("const b = useH.bind(null, true);", 1),
            ("const table = { h: useH }; table.h(true);", 1),
            ("take(useH);", 1),
            ("const C = () => { const useI = () => useH(); };", 1),
            ("useH`x`;", 1),
            ("(useH as any)(true);", 1),
            ("new useH(true);", 1),
            ("export { useH, useH as useB };", 0),
            ("export default useH;", 0),
            ("const x: typeof useH = null;", 0),
        ] {
            assert_eq!(reads(src), n, "{src}");
        }
        let file = |src: &str| facts_of(src).reads;
        assert_eq!(
            file("import { g } from \"./g\";\ng(); g();"),
            vec![named("/root/g.tsx", "g"); 2]
        );
        assert_eq!(
            file("function Comp() {}\nconst el = <Comp />;"),
            vec![named("/root/a.tsx", "Comp")]
        );
        assert_eq!(
            file("import H from \"./h\";\nH();"),
            vec![named("/root/h.tsx", "default")]
        );
        let h = vec![ValueRef::File(PathBuf::from("/root/h.tsx"))];
        assert_eq!(file("import * as H from \"./h\";\nH.useH();"), h);
        assert_eq!(file("const m = import(\"./h\");"), h);
        assert_eq!(file("const m = require(\"./h\");"), h);
        assert_eq!(file("export * as ns from \"./h\";"), h);
        assert!(file("export * from \"./h\";").is_empty());
    }

    /// A direct `eval` may read any binding visible where it stands: every
    /// top-level name and import of the module is read there, in a nested
    /// function or a class member too; an indirect one reads none (#501).
    #[test]
    fn a_direct_eval_reads_every_binding_of_the_module() {
        let named = |file: &str, name: &str| ValueRef::Named(PathBuf::from(file), name.to_string());
        let reads = |src: &str| -> usize {
            let own = named("/root/a.tsx", "useH");
            facts_of(&format!("function useH(o?: boolean) {{}}\n{src}"))
                .reads
                .iter()
                .filter(|r| **r == own)
                .count()
        };
        for (src, n) in [
            ("const b = eval(\"useH\")(true);", 1),
            ("eval(\"x\");", 1),
            ("function f() { return () => eval(\"x\"); }", 1),
            ("class K { m() { eval(\"x\"); } }", 1),
            ("(eval)(\"x\");", 1),
            ("eval?.(\"x\");", 0),
            ("(0, eval)(\"x\");", 0),
            ("window.eval(\"x\");", 0),
            ("const eval = (s: string) => s;\neval(\"x\");", 0),
            ("({ useH: 1 }).useH; useH: for (;;) break useH;", 0),
        ] {
            assert_eq!(reads(src), n, "{src}");
        }
        let f = facts_of("import { g } from \"./g\";\nimport * as ns from \"./h\";\neval(\"g\");");
        assert_eq!(
            f.reads,
            vec![
                ValueRef::File(PathBuf::from("/root/h.tsx")),
                named("/root/g.tsx", "g")
            ]
        );
        assert_eq!(f.value_refs, f.reads);
    }
}
