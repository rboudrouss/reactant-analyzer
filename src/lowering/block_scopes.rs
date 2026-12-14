//! A block's bindings under names of their own (#521).
//!
//! The lowering binds every name of a function body in one environment, a
//! block's declarations included: `let y = 1; { let y = 5; } y` read `5`. So
//! before any reader sees the program, a block-scoped binding (`let`, `const`,
//! `using`, `class`, a function declared in a block of strict code, a `catch`
//! parameter, a `for` head) takes the name `y#s<offset>`, with every reference
//! to it, when its name means something else anywhere in the body it lands in:
//! another binding of that body, or a binding or global the body reads from
//! outside. [`crate::ir::source_name`] prints it `y`. A body where every name
//! means one thing is left as written.
//!
//! A read of the name in the block before its declaration resolves to the
//! block's binding, as in JavaScript: the lowering reads a name not yet bound,
//! ⊤, where JavaScript throws.
//!
//! The same resolution lists, at each direct `eval`, the bindings the code it
//! runs may read and assign ([`direct_evals`], #501).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::AstBuilder;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_syntax::scope::{ScopeFlags, ScopeId};

use crate::ir::splice::SPLICE_MARK;

/// Rename, in `program`, every block-scoped binding whose name means
/// something else in the body it lands in.
pub(crate) fn name_block_bindings<'a>(program: &mut Program<'a>, alloc: &'a Allocator) {
    let mut scopes = Scopes::default();
    scopes.visit_program(program);
    scopes.resolve = true;
    scopes.entered = 0;
    scopes.visit_program(program);
    let (decls, refs) = scopes.renames(alloc);
    if decls.is_empty() {
        return;
    }
    Rename {
        decls,
        refs,
        builder: AstBuilder::new(alloc),
    }
    .visit_program(program);
}

/// The bindings a direct `eval` may read or assign where it is called (#501):
/// every name the function bodies around the call bind, innermost first, as
/// the lowering names them. A `const` is never assigned.
#[derive(Debug, Clone, Default)]
pub struct EvalScope {
    pub reads: Vec<String>,
    pub writes: Vec<String>,
}

/// The scope of each direct `eval(…)` of `program`, by the offset of the
/// call: a callee that is the global `eval`, called without `?.`.
pub(crate) fn direct_evals(program: &Program) -> HashMap<u32, EvalScope> {
    let mut scopes = Scopes::default();
    scopes.visit_program(program);
    scopes.resolve = true;
    scopes.entered = 0;
    scopes.visit_program(program);
    scopes.evals
}

/// One scope: the names it binds, and the function body (or module) its
/// bindings land in.
struct Scope<'a> {
    parent: Option<usize>,
    body: usize,
    strict: bool,
    names: HashMap<&'a str, usize>,
}

struct Binding<'a> {
    name: &'a str,
    body: usize,
    /// Bound in a scope below its body's own.
    block: bool,
    /// Offset of its first declaration.
    at: u32,
    /// A `const` or `using`, which nothing assigns.
    constant: bool,
}

/// What a name means at one place: a binding, or a global.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Meaning {
    Binding(usize),
    Free,
}

/// The two walks over one program: the first declares every binding in its
/// scope, the second, once every scope holds its bindings, resolves every
/// reference. Both enter the scopes in the same order.
#[derive(Default)]
struct Scopes<'a> {
    scopes: Vec<Scope<'a>>,
    stack: Vec<usize>,
    entered: usize,
    resolve: bool,
    bindings: Vec<Binding<'a>>,
    /// Offset of each binding identifier → its binding.
    declared: HashMap<u32, usize>,
    /// Offset of each reference a binding of the program resolves → that
    /// binding.
    referenced: HashMap<u32, usize>,
    /// Every meaning each name has in each body (by its scope): its
    /// bindings there, and what it reads from outside, its nested functions'
    /// reads included.
    meanings: HashMap<(usize, &'a str), HashSet<Meaning>>,
    /// The binding identifiers being visited are a `var`'s.
    var: bool,
    /// The binding identifiers being visited are a `const`'s or a `using`'s.
    constant: bool,
    /// A function declaration's name, declared where the function is.
    declared_fn: Option<u32>,
    evals: HashMap<u32, EvalScope>,
}

impl<'a> Scopes<'a> {
    fn current(&self) -> usize {
        *self.stack.last().expect("a scope is entered")
    }

    /// The binding `name` reads from `scope`, `None` for a global.
    fn lookup(&self, scope: usize, name: &str) -> Option<usize> {
        let mut scope = Some(scope);
        while let Some(s) = scope {
            if let Some(&b) = self.scopes[s].names.get(name) {
                return Some(b);
            }
            scope = self.scopes[s].parent;
        }
        None
    }

    /// Every binding of the function bodies around `scope`, the innermost of
    /// each name.
    fn eval_scope(&self, scope: usize) -> EvalScope {
        let mut seen = HashSet::new();
        let mut visible = Vec::new();
        let mut scope = Some(scope);
        while let Some(s) = scope.filter(|&s| self.scopes[s].body != 0) {
            let mut own: Vec<usize> = self.scopes[s].names.values().copied().collect();
            own.sort_unstable();
            let shown = |b: &usize| seen.insert(crate::ir::source_name(self.bindings[*b].name));
            visible.extend(own.into_iter().filter(shown));
            scope = self.scopes[s].parent;
        }
        let names = |keep: &dyn Fn(&Binding) -> bool| {
            let bindings = visible.iter().map(|&b| &self.bindings[b]);
            let kept = bindings.filter(|b| keep(b));
            kept.map(|b| b.name.to_string()).collect()
        };
        EvalScope {
            reads: names(&|_| true),
            writes: names(&|b| !b.constant),
        }
    }

    fn declare(&mut self, scope: usize, id: &BindingIdentifier<'a>) {
        let name = id.name.as_str();
        let body = self.scopes[scope].body;
        let binding = match self.scopes[scope].names.get(name) {
            Some(&b) => b,
            None => {
                let b = self.bindings.len();
                self.bindings.push(Binding {
                    name,
                    body,
                    block: scope != body,
                    at: id.span.start,
                    constant: self.constant,
                });
                self.scopes[scope].names.insert(name, b);
                self.meanings
                    .entry((body, name))
                    .or_default()
                    .insert(Meaning::Binding(b));
                b
            }
        };
        self.declared.insert(id.span.start, binding);
    }

    /// The new name of each declaration and reference of a block binding
    /// whose name means more than one thing in its body.
    fn renames(&self, alloc: &'a Allocator) -> (HashMap<u32, &'a str>, HashMap<u32, &'a str>) {
        let renamed: HashMap<usize, &'a str> = self
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| b.block && self.meanings[&(b.body, b.name)].len() > 1)
            .map(|(i, b)| {
                let name = format!("{}{SPLICE_MARK}s{}", b.name, b.at);
                (i, alloc.alloc_str(&name))
            })
            .collect();
        let pick = |table: &HashMap<u32, usize>| {
            table
                .iter()
                .filter_map(|(at, b)| renamed.get(b).map(|name| (*at, *name)))
                .collect()
        };
        (pick(&self.declared), pick(&self.referenced))
    }
}

impl<'a> Visit<'a> for Scopes<'a> {
    fn enter_scope(&mut self, flags: ScopeFlags, _: &Cell<Option<ScopeId>>) {
        let id = self.entered;
        self.entered += 1;
        if !self.resolve {
            let parent = self.stack.last().copied();
            let own_body = parent.is_none()
                || flags.intersects(
                    ScopeFlags::Function | ScopeFlags::ClassStaticBlock | ScopeFlags::TsModuleBlock,
                );
            self.scopes.push(Scope {
                parent,
                body: match parent {
                    Some(p) if !own_body => self.scopes[p].body,
                    _ => id,
                },
                strict: flags.contains(ScopeFlags::StrictMode)
                    || parent.is_some_and(|p| self.scopes[p].strict),
                names: HashMap::new(),
            });
        }
        self.stack.push(id);
    }

    fn leave_scope(&mut self) {
        self.stack.pop();
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        for d in &it.declarations {
            self.var = it.kind == VariableDeclarationKind::Var;
            self.constant = matches!(
                it.kind,
                VariableDeclarationKind::Const
                    | VariableDeclarationKind::Using
                    | VariableDeclarationKind::AwaitUsing
            );
            self.visit_binding_pattern(&d.id);
            self.var = false;
            self.constant = false;
            if let Some(init) = &d.init {
                self.visit_expression(init);
            }
        }
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        let var = std::mem::take(&mut self.var);
        let constant = std::mem::take(&mut self.constant);
        if it.is_declaration()
            && let Some(id) = &it.id
        {
            if !self.resolve {
                // Sloppy code also binds a block's function in its body
                // (Annex B): that one binding, never renamed.
                let here = self.current();
                let scope = match self.scopes[here].strict {
                    true => here,
                    false => self.scopes[here].body,
                };
                self.declare(scope, id);
            }
            self.declared_fn = Some(id.span.start);
        }
        walk::walk_function(self, it, flags);
        self.var = var;
        self.constant = constant;
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let var = std::mem::take(&mut self.var);
        let constant = std::mem::take(&mut self.constant);
        walk::walk_arrow_function_expression(self, it);
        self.var = var;
        self.constant = constant;
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if self
            .declared_fn
            .take_if(|at| *at == it.span.start)
            .is_some()
            || self.resolve
        {
            return;
        }
        let here = self.current();
        let scope = match self.var {
            true => self.scopes[here].body,
            false => here,
        };
        self.declare(scope, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if !self.resolve {
            return;
        }
        let name = it.name.as_str();
        let here = self.current();
        let binding = self.lookup(here, name);
        let meaning = match binding {
            Some(b) => {
                self.referenced.insert(it.span.start, b);
                Meaning::Binding(b)
            }
            None => Meaning::Free,
        };
        // Every body from here out to the one binding the name reads it.
        let until = binding.map(|b| self.bindings[b].body);
        let mut body = self.scopes[here].body;
        loop {
            self.meanings
                .entry((body, name))
                .or_default()
                .insert(meaning);
            match self.scopes[body].parent {
                Some(p) if Some(body) != until => body = self.scopes[p].body,
                _ => break,
            }
        }
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if self.resolve
            && !it.optional
            && let Expression::Identifier(callee) = it.callee.get_inner_expression()
            && callee.name == "eval"
            && self.lookup(self.current(), "eval").is_none()
        {
            let scope = self.eval_scope(self.current());
            self.evals.insert(it.span.start, scope);
        }
        walk::walk_call_expression(self, it);
    }

    // Types bind and read no value.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
    fn visit_ts_type_parameter_declaration(&mut self, _: &TSTypeParameterDeclaration<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_class_implements(&mut self, _: &TSClassImplements<'a>) {}
}

/// The rename itself: each renamed declaration and reference by offset. A
/// shorthand `({ y } = o)` keeps reading member `y`: it becomes
/// `({ y: y#s… } = o)`.
struct Rename<'a> {
    decls: HashMap<u32, &'a str>,
    refs: HashMap<u32, &'a str>,
    builder: AstBuilder<'a>,
}

impl<'a> VisitMut<'a> for Rename<'a> {
    fn visit_binding_identifier(&mut self, it: &mut BindingIdentifier<'a>) {
        if let Some(name) = self.decls.get(&it.span.start) {
            it.name = (*name).into();
        }
    }

    fn visit_identifier_reference(&mut self, it: &mut IdentifierReference<'a>) {
        if let Some(name) = self.refs.get(&it.span.start) {
            it.name = (*name).into();
        }
    }

    fn visit_assignment_target_property(&mut self, it: &mut AssignmentTargetProperty<'a>) {
        if let AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) = it
            && self.refs.contains_key(&p.binding.span.start)
        {
            let (span, at, name) = (p.span, p.binding.span, p.binding.name);
            let key = PropertyKey::new_static_identifier(at, name, &self.builder);
            let binding = match p.init.take() {
                Some(init) => AssignmentTargetMaybeDefault::new_assignment_target_with_default(
                    span,
                    AssignmentTarget::new_assignment_target_identifier(at, name, &self.builder),
                    init,
                    &self.builder,
                ),
                None => AssignmentTargetMaybeDefault::new_assignment_target_identifier(
                    at,
                    name,
                    &self.builder,
                ),
            };
            *it = AssignmentTargetProperty::new_assignment_target_property_property(
                span,
                key,
                binding,
                false,
                &self.builder,
            );
        }
        walk_mut::walk_assignment_target_property(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    /// Every identifier of `src` after the rename, binding or reference, in
    /// source order, as `name@offset`.
    fn renamed(src: &str) -> Vec<String> {
        #[derive(Default)]
        struct Names(Vec<(u32, String)>);
        impl<'a> Visit<'a> for Names {
            fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
                self.0.push((it.span.start, it.name.to_string()));
            }
            fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
                self.0.push((it.span.start, it.name.to_string()));
            }
        }
        let alloc = Allocator::default();
        let mut ret = Parser::new(&alloc, src, SourceType::tsx().with_module(true)).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        name_block_bindings(&mut ret.program, &alloc);
        let mut names = Names::default();
        names.visit_program(&ret.program);
        names.0.sort();
        names.0.into_iter().map(|(_, n)| n).collect()
    }

    fn salted(src: &str) -> Vec<String> {
        renamed(src)
            .into_iter()
            .filter(|n| n.contains(SPLICE_MARK))
            .collect()
    }

    #[test]
    fn a_block_binding_shadowing_its_body_takes_its_own_name() {
        let src = "function f() { let y = 1; { let y = 5; g(y); } return y; }";
        let at = src.find("y = 5").unwrap();
        assert_eq!(
            salted(src),
            [format!("y#s{at}"), format!("y#s{at}")],
            "the inner declaration and its read, not the outer ones"
        );
    }

    #[test]
    fn every_block_scope_names_its_own_binding() {
        for src in [
            "function f(y) { if (c) { const y = 2; g(y); } else { const y = 3; g(y); } return y; }",
            "function f() { let i = 0; for (let i = 5; i < 9; i++) g(i); return i; }",
            "function f(xs) { let x = 0; for (const x of xs) g(x); return x; }",
            "function f(o) { let k = 0; for (const k in o) g(k); return k; }",
            "function f() { let i = 0; for (let j = 0; j < 9; j++) { let i = j; g(i); } return i; }",
            "function f(e) { try { g(); } catch (e) { h(e); } return e; }",
            "function f(e) { try { g(); } catch ({ e }) { h(e); } return e; }",
            "function f(y, k) { switch (k) { case 1: let y = 2; g(y); } return y; }",
            "function f(y) { l: { const y = 2; g(y); } return y; }",
            "function f(y) { { class y {} g(y); } return y; }",
            "function f(y) { { function y() {} g(y); } return y; }",
            "function f(y) { { const [y] = g(); h(y); } return y; }",
            "import y from 'm'; function f() { { const y = 2; g(y); } return y; }",
            "function f() { { const window = 2; g(window); } return window; }",
            "function f(y) { { let y = 2; g(() => y); } return y; }",
        ] {
            assert!(!salted(src).is_empty(), "{src}");
            let outer = ["y", "i", "x", "k", "e", "window"];
            assert!(
                renamed(src).iter().any(|n| outer.contains(&n.as_str())),
                "the outer binding keeps its name: {src}"
            );
        }
    }

    #[test]
    fn a_name_that_means_one_thing_is_left_as_written() {
        for src in [
            "function f() { { let y = 5; g(y); } }",
            "function f() { if (c) { const y = 2; g(y); } }",
            "function f() { for (let i = 0; i < 9; i++) g(i); }",
            "function f() { try { g(); } catch (e) { h(e); } }",
            "function f() { { var y = 5; } return y; }",
            "function f() { const y = 1; return () => { let y = 2; return y; }; }",
            "function f() { let y = 1; return y; } function h() { { let y = 2; g(y); } }",
        ] {
            assert!(salted(src).is_empty(), "{src}: {:?}", salted(src));
        }
    }

    #[test]
    fn a_closure_reads_the_binding_of_the_scope_it_is_written_in() {
        // `after` was made in the block and reads the inner `y`; `before`
        // reads the outer one, called in the block or not.
        let src = "function f() { let y = 1; const before = () => y; \
                   { let y = 2; after = () => y; before(); } after(); return y; }";
        let names = renamed(src);
        let inner = format!("y#s{}", src.find("y = 2").unwrap());
        let inner_reads = names.iter().filter(|n| **n == inner).count();
        assert_eq!(inner_reads, 2, "{names:?}");
        assert_eq!(names.iter().filter(|n| *n == "y").count(), 3, "{names:?}");
    }

    #[test]
    fn sibling_blocks_binding_one_name_each_take_their_own() {
        // A closure made in the first block reads its `y`, called or not
        // after the second.
        let src = "function f() { { let y = 1; h = () => y; } { let y = 2; g(y); } h(); }";
        let first = format!("y#s{}", src.find("y = 1").unwrap());
        let second = format!("y#s{}", src.find("y = 2").unwrap());
        assert_eq!(salted(src), [first.clone(), first, second.clone(), second]);
    }

    #[test]
    fn a_closure_that_shadows_what_it_reads_renames_inside_itself() {
        let src = "function f(y) { return () => { { let y = 2; g(y); } return y; }; }";
        assert_eq!(salted(src).len(), 2);
    }

    #[test]
    fn a_read_before_the_declaration_in_its_block_is_the_inner_binding() {
        let src = "function f() { let y = 1; { g(y); let y = 2; } return y; }";
        let inner = format!("y#s{}", src.find("y = 2").unwrap());
        assert_eq!(salted(src), [inner.clone(), inner]);
    }

    #[test]
    fn a_shorthand_destructuring_assignment_keeps_its_member() {
        let alloc = Allocator::default();
        let src = "function f(o) { let y = 1; { let y; ({ y } = o); g(y); } return y; }";
        let mut ret = Parser::new(&alloc, src, SourceType::tsx()).parse();
        name_block_bindings(&mut ret.program, &alloc);
        let printed = format!("{:?}", ret.program.body[0]);
        let has = |node: &str| printed.contains(node);
        assert!(has("AssignmentTargetPropertyProperty"), "{printed}");
        assert!(!has("AssignmentTargetPropertyIdentifier"), "{printed}");
    }

    #[test]
    fn sloppy_code_binds_a_block_function_in_its_body() {
        let alloc = Allocator::default();
        let src = "function f(y) { { function y() {} } return y; }";
        let mut ret = Parser::new(&alloc, src, SourceType::cjs()).parse();
        name_block_bindings(&mut ret.program, &alloc);
        let mut names = Vec::new();
        struct Names<'v>(&'v mut Vec<String>);
        impl<'a> Visit<'a> for Names<'_> {
            fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
                self.0.push(it.name.to_string());
            }
        }
        Names(&mut names).visit_program(&ret.program);
        assert!(names.iter().all(|n| !n.contains(SPLICE_MARK)), "{names:?}");
    }

    /// Each direct `eval` of `src`, in source order, after the rename.
    fn evals(src: &str) -> Vec<EvalScope> {
        let alloc = Allocator::default();
        let mut ret = Parser::new(&alloc, src, SourceType::tsx().with_module(true)).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        name_block_bindings(&mut ret.program, &alloc);
        let mut evals: Vec<_> = direct_evals(&ret.program).into_iter().collect();
        evals.sort_by_key(|(at, _)| *at);
        evals.into_iter().map(|(_, scope)| scope).collect()
    }

    #[test]
    fn a_direct_eval_sees_every_binding_of_the_bodies_around_it() {
        let src = "const m = 1; function f(p) { let y = 1; const c = 2; \
                   const g = () => { let z; { let y = 3; eval(s); } }; }";
        let [scope] = &evals(src)[..] else { panic!() };
        assert_eq!(scope.reads, ["y", "z", "p", "c", "g"]);
        assert_eq!(scope.writes, ["y", "z", "p"]);
    }

    #[test]
    fn a_direct_eval_sees_a_shadowing_binding_by_its_new_name_and_not_the_outer() {
        let src = "function f() { let y = 1; { let y = 3; eval(s); } return y; }";
        let [scope] = &evals(src)[..] else { panic!() };
        let inner = format!("y#s{}", src.find("y = 3").unwrap());
        assert_eq!(scope.reads, [inner]);
    }

    #[test]
    fn an_indirect_eval_sees_none() {
        let src = "function f(ev) { let y = 1; (0, eval)(s); eval?.(s); window.eval(s); \
                   ev(s); new Function(s)(); (eval)(s); (eval as any)(s); }";
        let scopes = evals(src);
        assert_eq!(scopes.len(), 2, "{scopes:?}");
    }
}
