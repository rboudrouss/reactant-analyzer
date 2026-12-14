//! Where the lowering binds a function declaration (#529).
//!
//! JavaScript binds it from the start of its scope. The function is observable
//! only through its name, so binding it just before the first statement that
//! can reach that name is the same program, and its closure then captures
//! every binding made until there.

use std::collections::HashSet;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The functions `stmts`, one scope, declare: one per name, the last, with
/// the index of its statement.
pub(super) fn declared_functions<'s, 'a: 's>(
    stmts: impl Iterator<Item = &'s Statement<'a>>,
) -> Vec<(usize, &'s Function<'a>)> {
    let mut functions: Vec<(usize, &Function)> = Vec::new();
    for (at, stmt) in stmts.enumerate() {
        let Statement::FunctionDeclaration(f) = stmt else {
            continue;
        };
        // An overload signature or an ambient declaration binds nothing.
        if f.body.is_none() {
            continue;
        }
        functions.retain(|(_, earlier)| name_of(earlier) != name_of(f));
        functions.push((at, f));
    }
    functions
}

/// [`declared_functions`] of `stmts`, each with the index of the statement it
/// is bound before, in binding order: its own, or an earlier one that names
/// it, itself or through the bodies of the functions it names.
pub(super) fn schedule<'s, 'a>(stmts: &'s [Statement<'a>]) -> Vec<(usize, &'s Function<'a>)> {
    let mut functions = declared_functions(stmts.iter());
    let Some(last) = functions.iter().map(|(at, _)| *at).max() else {
        return functions;
    };
    let bodies: Vec<Mentions> = functions
        .iter()
        .map(|(_, f)| Mentions::of(|m| m.visit_function(f, ScopeFlags::Function)))
        .collect();
    let mut reached = vec![false; functions.len()];
    for (at, stmt) in stmts.iter().enumerate().take(last) {
        if matches!(stmt, Statement::FunctionDeclaration(_)) {
            continue;
        }
        let mut pending = vec![Mentions::of(|m| m.visit_statement(stmt))];
        while let Some(mentions) = pending.pop() {
            for (i, (bound_at, f)) in functions.iter_mut().enumerate() {
                if reached[i] || !mentions.may_name(name_of(f)) {
                    continue;
                }
                reached[i] = true;
                *bound_at = at.min(*bound_at);
                pending.push(bodies[i].clone());
            }
        }
    }
    functions.sort_by_key(|(at, f)| (*at, f.span.start));
    functions
}

fn name_of<'a>(f: &Function<'a>) -> &'a str {
    f.id.as_ref().map_or("", |id| id.name.as_str())
}

/// The names a piece of code reads, assigns or declares with `var`.
#[derive(Default, Clone)]
struct Mentions<'a>(HashSet<&'a str>);

impl<'a> Mentions<'a> {
    fn of(walk: impl FnOnce(&mut Self)) -> Self {
        let mut mentions = Self::default();
        walk(&mut mentions);
        mentions
    }

    /// A direct `eval` may name anything.
    fn may_name(&self, name: &str) -> bool {
        self.0.contains(name) || self.0.contains("eval")
    }
}

impl<'a> Visit<'a> for Mentions<'a> {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.0.insert(it.name.as_str());
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if it.kind == VariableDeclarationKind::Var {
            self.0.extend(
                it.id
                    .get_binding_identifiers()
                    .iter()
                    .map(|id| id.name.as_str()),
            );
        }
        walk::walk_variable_declarator(self, it);
    }

    // Types read no value.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    /// The body of `function f` in `src`, as `name@index` per bound function.
    fn scheduled(body: &str) -> Vec<String> {
        let src = format!("function f() {{ {body} }}");
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, &src, SourceType::tsx()).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        let Some(Statement::FunctionDeclaration(f)) = ret.program.body.first() else {
            panic!("no function");
        };
        schedule(&f.body.as_ref().unwrap().statements)
            .iter()
            .map(|(at, f)| format!("{}@{at}", name_of(f)))
            .collect()
    }

    #[test]
    fn a_function_stays_where_it_stands_when_nothing_earlier_names_it() {
        for (body, expected) in [
            ("function g() {} g();", vec!["g@0"]),
            ("const x = 1; function g() { x; } return g;", vec!["g@1"]),
            (
                "function a() { b(); } const x = 1; function b() {}",
                vec!["a@0", "b@2"],
            ),
            (
                "function a() { b(); } function b() { a(); } a();",
                vec!["a@0", "b@1"],
            ),
            ("let t: typeof g; function g() {}", vec!["g@1"]),
        ] {
            assert_eq!(scheduled(body), expected, "{body}");
        }
    }

    #[test]
    fn an_earlier_statement_that_can_reach_it_moves_it_up() {
        for (body, expected) in [
            ("g(); function g() {}", vec!["g@0"]),
            ("x(); g(); return 1; function g() {}", vec!["g@1"]),
            (
                "x(); useEffect(() => { g(); }); function g() {}",
                vec!["g@1"],
            ),
            (
                "x(); return <button onClick={g} />; function g() {}",
                vec!["g@1"],
            ),
            (
                "x(); return <Inner />; function Inner() {}",
                vec!["Inner@1"],
            ),
            ("x(); g = y; function g() {}", vec!["g@1"]),
            ("x(); var g = y; function g() {}", vec!["g@1"]),
            ("x(); eval(s); function g() {}", vec!["g@1"]),
        ] {
            assert_eq!(scheduled(body), expected, "{body}");
        }
    }

    #[test]
    fn a_statement_reaches_what_the_functions_it_names_name() {
        let body =
            "x(); a(); return 1; function a() { b(); } function b() { c(); } function c() {}";
        assert_eq!(scheduled(body), ["a@1", "b@1", "c@1"]);
    }

    #[test]
    fn the_last_declaration_of_a_name_is_the_one_bound() {
        assert_eq!(scheduled("function g() {} g(); function g() {}"), ["g@1"]);
        let overloads = "function g(a: string); function g(a: any) {}";
        assert_eq!(scheduled(overloads), ["g@1"]);
    }
}
