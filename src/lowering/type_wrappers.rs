//! The program without the wrappers that mean nothing at run time (#520).
//!
//! `(useH as any)()`, `useH!()`, `<T>x`, `x satisfies T`, `useH<T>`, the type
//! arguments of `f<T>()` and a parenthesized expression evaluate what they
//! wrap: a hook called through
//! one is a hook call, a setter written through one is a write. Every reader
//! of the analysis reads the program after this pass, so none of them has to
//! look through a wrapper on its own. An assignment target (`(x as any) = v`,
//! `x!++`) and the last link of an optional chain (`a?.b!`) lose theirs too.

use oxc_allocator::{Allocator, TakeIn};
use oxc_ast::ast::*;
use oxc_ast_visit::{VisitMut, walk_mut};

/// Erase, in `program`, every wrapper of an expression that has no meaning at
/// run time.
pub(crate) fn erase_type_wrappers<'a>(program: &mut Program<'a>, alloc: &'a Allocator) {
    Erase { alloc }.visit_program(program);
}

struct Erase<'a> {
    alloc: &'a Allocator,
}

fn is_wrapper(e: &Expression) -> bool {
    matches!(
        e,
        Expression::ParenthesizedExpression(_)
            | Expression::TSAsExpression(_)
            | Expression::TSSatisfiesExpression(_)
            | Expression::TSInstantiationExpression(_)
            | Expression::TSNonNullExpression(_)
            | Expression::TSTypeAssertion(_)
    )
}

/// `it` wraps what a target may be: a name or a member.
fn wraps_a_target(it: &SimpleAssignmentTarget) -> bool {
    let inner = match it {
        SimpleAssignmentTarget::TSAsExpression(e) => &e.expression,
        SimpleAssignmentTarget::TSSatisfiesExpression(e) => &e.expression,
        SimpleAssignmentTarget::TSNonNullExpression(e) => &e.expression,
        SimpleAssignmentTarget::TSTypeAssertion(e) => &e.expression,
        _ => return false,
    };
    matches!(
        inner.get_inner_expression(),
        Expression::Identifier(_)
            | Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_)
            | Expression::PrivateFieldExpression(_)
    )
}

impl<'a> VisitMut<'a> for Erase<'a> {
    fn visit_expression(&mut self, it: &mut Expression<'a>) {
        if is_wrapper(it) {
            *it = it.take_in(&self.alloc).into_inner_expression();
        }
        walk_mut::walk_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &mut CallExpression<'a>) {
        it.type_arguments = None;
        walk_mut::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &mut NewExpression<'a>) {
        it.type_arguments = None;
        walk_mut::walk_new_expression(self, it);
    }

    fn visit_simple_assignment_target(&mut self, it: &mut SimpleAssignmentTarget<'a>) {
        if wraps_a_target(it) {
            let inner = match it.take_in(&self.alloc) {
                SimpleAssignmentTarget::TSAsExpression(e) => e.unbox().expression,
                SimpleAssignmentTarget::TSSatisfiesExpression(e) => e.unbox().expression,
                SimpleAssignmentTarget::TSNonNullExpression(e) => e.unbox().expression,
                SimpleAssignmentTarget::TSTypeAssertion(e) => e.unbox().expression,
                _ => unreachable!("a wrapped target"),
            };
            *it = match inner.into_inner_expression() {
                Expression::Identifier(e) => SimpleAssignmentTarget::AssignmentTargetIdentifier(e),
                Expression::StaticMemberExpression(e) => {
                    SimpleAssignmentTarget::StaticMemberExpression(e)
                }
                Expression::ComputedMemberExpression(e) => {
                    SimpleAssignmentTarget::ComputedMemberExpression(e)
                }
                Expression::PrivateFieldExpression(e) => {
                    SimpleAssignmentTarget::PrivateFieldExpression(e)
                }
                _ => unreachable!("a name or a member"),
            };
        }
        walk_mut::walk_simple_assignment_target(self, it);
    }

    fn visit_chain_element(&mut self, it: &mut ChainElement<'a>) {
        let chainable =
            |e: &Expression| e.is_member_expression() || matches!(e, Expression::CallExpression(_));
        if let ChainElement::TSNonNullExpression(e) = it
            && chainable(e.expression.get_inner_expression())
        {
            let ChainElement::TSNonNullExpression(e) = it.take_in(&self.alloc) else {
                unreachable!("a non-null link")
            };
            *it = e
                .unbox()
                .expression
                .into_inner_expression()
                .into_chain_element()
                .expect("a member or a call");
        }
        walk_mut::walk_chain_element(self, it);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_ast_visit::Visit;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    /// The wrappers `src` still holds once erased.
    fn wrappers_left(src: &str, ts: bool) -> Vec<String> {
        #[derive(Default)]
        struct Left(Vec<String>);
        impl<'a> Visit<'a> for Left {
            fn enter_node(&mut self, kind: oxc_ast::AstKind<'a>) {
                use oxc_ast::AstKind as K;
                if matches!(
                    kind,
                    K::ParenthesizedExpression(_)
                        | K::TSAsExpression(_)
                        | K::TSSatisfiesExpression(_)
                        | K::TSInstantiationExpression(_)
                        | K::TSNonNullExpression(_)
                        | K::TSTypeAssertion(_)
                        | K::TSTypeParameterInstantiation(_)
                ) {
                    self.0.push(format!("{kind:?}"));
                }
            }
        }
        let alloc = Allocator::default();
        let source_type = match ts {
            true => SourceType::ts(),
            false => SourceType::tsx(),
        };
        let mut ret = Parser::new(&alloc, src, source_type).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        erase_type_wrappers(&mut ret.program, &alloc);
        let mut left = Left::default();
        left.visit_program(&ret.program);
        left.0
    }

    #[test]
    fn every_wrapper_of_a_value_is_erased() {
        for src in [
            "(useH as any)();",
            "(useH as unknown as () => number)();",
            "useH!();",
            "(useH satisfies Function)();",
            "(useH<number>)();",
            "const useA = useH as any; useA();",
            "(hooks as any).useH();",
            "useEffect(fn as any, deps as any);",
            "useMemo(() => a, [a] as const);",
            "const C2 = C as any; memo(C as any);",
            "(((f)))(x);",
            "useState<number>(0); new Map<string, number>();",
        ] {
            assert_eq!(wrappers_left(src, false), Vec::<String>::new(), "{src}");
        }
        assert_eq!(wrappers_left("(<any>useH)();", true), Vec::<String>::new());
    }

    #[test]
    fn a_wrapped_target_is_written_through() {
        for src in [
            "(x as any) = 1;",
            "(x as any)++;",
            "x! += 1;",
            "(o.k as any) = 1;",
            "(o[k] satisfies number)--;",
            "[(x as any), y!] = a;",
            "({ k: (x as any) } = o);",
        ] {
            assert_eq!(wrappers_left(src, false), Vec::<String>::new(), "{src}");
        }
    }

    #[test]
    fn the_last_link_of_a_chain_is_unwrapped() {
        assert_eq!(wrappers_left("a?.b!;", false), Vec::<String>::new());
        assert_eq!(wrappers_left("a?.b()!;", false), Vec::<String>::new());
        assert_eq!(wrappers_left("a?.b!.c;", false), Vec::<String>::new());
    }
}
