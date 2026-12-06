//! Where a file uses names that may stand for a module object (#419, #422):
//! its own top-level bindings and every name it imports from a program file.
//! A use is recorded when it may let the program change what the object
//! holds: a write rooted at the name, a call through a member chain off it
//! (the chain's object is the call's receiver), or the name or a chain off it
//! read as a value (an argument, a right-hand side, a return, a spread, a JSX
//! attribute, an interpolation, …). The resolver judges each against the
//! object ([`crate::ir::ModuleTable::const_uses`]). A static member read
//! (`X.a.b`, a literal computed key), `typeof`, an import or an export
//! specifier and a type position are not recorded. React's uses of a context
//! are recorded as such, where the lowering places them (#28): the first
//! argument of its `useContext`, an element's type at its opening tag; and a
//! write names the member it assigns (`X.displayName = …`).
//!
//! Scope is followed as the install scan follows it
//! ([`super::module_facts`]): a name a parameter or a declaration of an
//! enclosing function, block, `catch`, `switch` or loop head binds is that
//! local, not the module's, so a use of it is none of the object's. A scope
//! the scan does not read leaves the name the module's (fail closed: a use
//! of it may only void the object).
//!
//! Ported from #419's scan (`f522117`, `src/lowering/const_scan.rs`), with
//! the member a receiver's call names (#422).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use oxc_ast::AstKind;
use oxc_ast::ast::{
    ArrowFunctionExpression, BlockStatement, CatchClause, Expression, ForInStatement,
    ForOfStatement, ForStatement, ForStatementInit, ForStatementLeft, Function,
    IdentifierReference, ImportDeclarationSpecifier, ImportExpression, ImportOrExportKind, Program,
    Statement, StaticBlock, SwitchStatement, UnaryOperator,
};

use super::module_facts::{declarators, declared, parameters};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use crate::ir::SourceMap;
use crate::ir::module::{ConstUse, ConstUseKind};
use crate::resolver::ImportResolver;

/// What [`scan`] finds in one file.
#[derive(Debug, Default)]
pub(crate) struct ConstScan {
    pub uses: Vec<ConstUse>,
    /// `import * as ns from "./x"`: the local, and the file.
    pub namespaces: Vec<(String, PathBuf)>,
    /// Files whose namespace object the file hands on as a value: an
    /// `import("./x")`, an `export * as ns from "./x"`.
    pub opened: Vec<PathBuf>,
}

/// The member a literal computed key names, as the language converts it
/// (`o[2]` is `o["2"]`), the same spelling a literal's numeric key gets.
pub(crate) fn literal_key(key: &Expression) -> Option<String> {
    match key.get_inner_expression() {
        Expression::StringLiteral(s) => Some(s.value.to_string()),
        Expression::NumericLiteral(n) => Some(n.value.to_string()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref())
            .map(|s| s.to_string()),
        _ => None,
    }
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

struct Scan<'a, 'r> {
    roots: HashSet<String>,
    /// The names each enclosing scope binds, outermost first.
    shadows: Vec<HashSet<String>>,
    stack: Vec<AstKind<'a>>,
    out: ConstScan,
    file: &'r Path,
    resolver: &'r dyn ImportResolver,
    smap: &'r SourceMap,
    /// The local names of React's `useContext`, and of React's module
    /// object (`React.useContext`).
    use_context: HashSet<String>,
    react: HashSet<String>,
}

impl<'a> Scan<'a, '_> {
    /// Run `f` in a scope binding `names`.
    fn scoped(&mut self, names: HashSet<String>, f: impl FnOnce(&mut Self)) {
        self.shadows.push(names);
        f(self);
        self.shadows.pop();
    }

    fn unshadowed(&self, name: &str) -> bool {
        !self.shadows.iter().any(|s| s.contains(name))
    }

    /// `callee` is React's `useContext`.
    fn is_use_context(&self, callee: &Expression<'a>) -> bool {
        match callee.get_inner_expression() {
            Expression::Identifier(i) => {
                self.use_context.contains(i.name.as_str()) && self.unshadowed(&i.name)
            }
            Expression::StaticMemberExpression(m) => {
                m.property.name == "useContext"
                    && matches!(m.object.get_inner_expression(), Expression::Identifier(i)
                        if self.react.contains(i.name.as_str()) && self.unshadowed(&i.name))
            }
            _ => false,
        }
    }

    fn push(&mut self, root: String, path: Vec<String>, kind: ConstUseKind, at: Option<u32>) {
        self.out.uses.push(ConstUse {
            root,
            path,
            kind,
            member: None,
            at: at.and_then(|o| self.smap.span_at(o)),
        });
    }

    /// The type of a JSX element, `<X>` or a member chain off it
    /// (`<X.Provider>`): recorded at its opening tag, where the lowering
    /// places the element. `None`: no element's type.
    fn element(&self, id: &IdentifierReference<'a>) -> Option<Option<(Vec<String>, u32)>> {
        let mut path = Vec::new();
        let mut span = id.span;
        for ancestor in self.stack.iter().rev() {
            match ancestor {
                AstKind::JSXMemberExpression(m) if m.object.span() == span => {
                    path.push(m.property.name.to_string());
                    span = m.span;
                }
                AstKind::JSXOpeningElement(o) if o.name.span() == span => {
                    return Some(Some((path, o.span.start)));
                }
                AstKind::JSXClosingElement(_) => return Some(None),
                _ => return None,
            }
        }
        None
    }

    fn classify(&mut self, id: &IdentifierReference<'a>) {
        let root = id.name.to_string();
        if let Some(element) = self.element(id) {
            if let Some((path, at)) = element {
                self.push(root, path, ConstUseKind::Element, Some(at));
            }
            return;
        }
        // A write: inside an assignment's target, an update, a `delete`, a
        // loop head's target, up to the enclosing function. A member the
        // name is the object of, assigned (`X.displayName = …`), is that
        // member's write.
        for kind in self.stack.iter().rev() {
            let write = match kind {
                AstKind::AssignmentExpression(a) => contains(a.left.span(), id.span),
                AstKind::UpdateExpression(_) => true,
                AstKind::UnaryExpression(u) => {
                    u.operator == UnaryOperator::Delete && contains(u.argument.span(), id.span)
                }
                AstKind::ForInStatement(f) => contains(f.left.span(), id.span),
                AstKind::ForOfStatement(f) => contains(f.left.span(), id.span),
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => break,
                _ => false,
            };
            if write {
                let member = match self.stack.iter().rev().take(2).collect::<Vec<_>>()[..] {
                    [
                        AstKind::StaticMemberExpression(m),
                        AstKind::AssignmentExpression(a),
                    ] if m.object.span() == id.span && a.left.span() == m.span => {
                        vec![m.property.name.to_string()]
                    }
                    _ => Vec::new(),
                };
                self.push(root, member, ConstUseKind::Write, None);
                return;
            }
        }
        // The static member chain off the name, then what reads it.
        let mut path = Vec::new();
        let mut span = id.span;
        let mut kind = None;
        // The chain is a call's callee or a tag, which binds `this` to its
        // receiver, not a `new`'s.
        let mut this_call = false;
        let mut at = None;
        for ancestor in self.stack.iter().rev() {
            match ancestor {
                AstKind::CallExpression(c)
                    if path.is_empty()
                        && c.arguments.first().is_some_and(|a| a.span() == span)
                        && self.is_use_context(&c.callee) =>
                {
                    kind = Some(ConstUseKind::ContextRead);
                    at = Some(c.span.start);
                    break;
                }
                AstKind::StaticMemberExpression(m) if m.object.span() == span => {
                    path.push(m.property.name.to_string());
                    span = m.span;
                }
                AstKind::ComputedMemberExpression(m) if m.object.span() == span => {
                    match literal_key(&m.expression) {
                        Some(name) => {
                            path.push(name);
                            span = m.span;
                        }
                        // A key no literal names may read any member.
                        None => {
                            kind = Some(ConstUseKind::Value);
                            break;
                        }
                    }
                }
                AstKind::ParenthesizedExpression(e) if e.expression.span() == span => span = e.span,
                AstKind::TSAsExpression(e) if e.expression.span() == span => span = e.span,
                AstKind::TSSatisfiesExpression(e) if e.expression.span() == span => span = e.span,
                AstKind::TSNonNullExpression(e) if e.expression.span() == span => span = e.span,
                AstKind::TSTypeAssertion(e) if e.expression.span() == span => span = e.span,
                AstKind::ChainExpression(e) if e.expression.span() == span => span = e.span,
                AstKind::CallExpression(c) if c.callee.span() == span => {
                    kind = Some(ConstUseKind::Receiver);
                    this_call = true;
                    break;
                }
                AstKind::TaggedTemplateExpression(t) if t.tag.span() == span => {
                    kind = Some(ConstUseKind::Receiver);
                    this_call = true;
                    break;
                }
                AstKind::NewExpression(n) if n.callee.span() == span => {
                    kind = Some(ConstUseKind::Receiver);
                    break;
                }
                AstKind::UnaryExpression(u) if u.operator == UnaryOperator::Typeof => break,
                AstKind::ExportSpecifier(_)
                | AstKind::ImportSpecifier(_)
                | AstKind::TSTypeQuery(_)
                | AstKind::TSQualifiedName(_)
                | AstKind::TSTypeReference(_) => break,
                _ => {
                    kind = Some(ConstUseKind::Value);
                    break;
                }
            }
        }
        if let Some(kind) = kind {
            // The call's receiver is the chain's object, and the member it
            // calls the chain's last key: a call or a tag binds `this` to
            // the receiver; a `new` names no member here.
            let member = match kind {
                ConstUseKind::Receiver => path.pop().filter(|_| this_call),
                _ => None,
            };
            self.out.uses.push(ConstUse {
                root,
                path,
                kind,
                member,
                at: at.and_then(|o| self.smap.span_at(o)),
            });
        }
    }
}

impl<'a> Visit<'a> for Scan<'a, '_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.stack.push(kind);
    }

    fn leave_node(&mut self, _kind: AstKind<'a>) {
        self.stack.pop();
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        let name = it.name.as_str();
        if self.roots.contains(name) && !self.shadows.iter().any(|s| s.contains(name)) {
            self.classify(it);
        }
        walk::walk_identifier_reference(self, it);
    }

    // The scopes a name may be shadowed in, as the install scan reads them.
    fn visit_function(&mut self, it: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        let mut names = parameters(&it.params);
        names.extend(it.id.iter().map(|i| i.name.to_string()));
        let stmts: &[Statement] = it.body.as_ref().map_or(&[], |b| &b.statements[..]);
        names.extend(declared(stmts));
        self.scoped(names, |s| walk::walk_function(s, it, flags));
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let mut names = parameters(&it.params);
        names.extend(declared(&it.body.statements));
        self.scoped(names, |s| walk::walk_arrow_function_expression(s, it));
    }

    fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
        self.scoped(declared(&it.body), |s| walk::walk_block_statement(s, it));
    }

    fn visit_static_block(&mut self, it: &StaticBlock<'a>) {
        self.scoped(declared(&it.body), |s| walk::walk_static_block(s, it));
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
        self.visit_expression(&it.discriminant);
        let mut names = HashSet::new();
        for case in &it.cases {
            names.extend(declared(&case.consequent));
        }
        self.scoped(names, |s| {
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
        let names = match &it.left {
            ForStatementLeft::VariableDeclaration(v) => declarators(v).collect(),
            _ => HashSet::new(),
        };
        self.scoped(names, |s| walk::walk_for_of_statement(s, it));
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.source
            && let Some(f) = self.resolver.resolve(self.file, s.value.as_str())
        {
            self.out.opened.push(f);
        }
        walk::walk_import_expression(self, it);
    }
}

/// The uses in `program` (file `file`) of its own top-level bindings and of
/// the names it imports from program files.
pub(crate) fn scan(
    program: &Program,
    file: &Path,
    resolver: &dyn ImportResolver,
    smap: &SourceMap,
) -> ConstScan {
    let mut roots: HashSet<String> = HashSet::new();
    let mut namespaces = Vec::new();
    let mut opened = Vec::new();
    let mut use_context = HashSet::new();
    let mut react = HashSet::new();
    for stmt in &program.body {
        match stmt {
            Statement::ImportDeclaration(decl)
                if decl.import_kind == ImportOrExportKind::Value
                    && decl.source.value == "react" =>
            {
                for spec in decl.specifiers.iter().flatten() {
                    let local = spec.local().name.to_string();
                    match spec {
                        ImportDeclarationSpecifier::ImportSpecifier(s)
                            if s.imported.name() == "useContext" =>
                        {
                            use_context.insert(local);
                        }
                        ImportDeclarationSpecifier::ImportSpecifier(_) => {}
                        _ => {
                            react.insert(local);
                        }
                    }
                }
            }
            Statement::ImportDeclaration(decl) if decl.import_kind == ImportOrExportKind::Value => {
                let Some(from) = resolver.resolve(file, decl.source.value.as_str()) else {
                    continue;
                };
                for spec in decl.specifiers.iter().flatten() {
                    let local = spec.local().name.to_string();
                    if let ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) = spec {
                        namespaces.push((local.clone(), from.clone()));
                    }
                    roots.insert(local);
                }
            }
            Statement::ExportAllDeclaration(decl) if decl.exported.is_some() => {
                if let Some(from) = resolver.resolve(file, decl.source.value.as_str()) {
                    opened.push(from);
                }
            }
            _ => {}
        }
    }
    roots.extend(super::top_level_binding_names(program));
    let mut s = Scan {
        roots,
        shadows: Vec::new(),
        stack: Vec::new(),
        out: ConstScan {
            namespaces,
            opened,
            ..ConstScan::default()
        },
        file,
        resolver,
        smap,
        use_context,
        react,
    };
    s.visit_program(program);
    s.out
}
