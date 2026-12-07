//! Detect top-level utility functions.
//!
//! A "utility" is a top-level function that is neither a React component
//! (returns JSX) nor a custom hook (`use*` naming convention) typically
//! pure helpers like `doOrNot` whose bodies the analyzer currently treats as
//! opaque calls. Mirrors [`crate::lowering::component_detector`] and
//! [`crate::lowering::hook_detector`].

use oxc_ast::ast::*;

use super::Candidate;
use super::body_scan::scan_body;
use super::detector::{self, FnItem};

pub type UtilityCandidate<'a> = Candidate<'a>;

/// Detect every top-level utility function in `program`.
///
/// `export default` is not visited: a default-exported top-level function is
/// (by React convention) a component, never a utility, so there is nothing to
/// classify here.
pub fn detect_utilities<'a>(program: &'a Program<'a>) -> Vec<UtilityCandidate<'a>> {
    detector::detect_fns(program, classify, None, None)
}

/// A function is a utility iff its name is neither a hook nor a component,
/// its body creates no JSX (a function creating elements renders them), it
/// calls no direct `eval`, which reads its parameters by a name the analysis
/// does not see (#485), and the component detector does not take it
/// (`function _Item()` calling a hook, #410).
fn classify(item: &FnItem) -> bool {
    is_utility(item.name)
        && !scan_body(&item.body.statements).jsx
        && !super::body_scan::calls_eval(item.params, item.body)
        && !super::component_detector::is_component(
            item.name,
            &item.body.statements,
            item.return_type,
        )
}

/// Returns `true` iff `name` is a utility (not a hook, not a component).
/// Components have an uppercase first letter; hooks start with `use`.
fn is_utility(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    // Hooks (shared predicate — see `super::is_hook_name`).
    if super::is_hook_name(name) {
        return false;
    }
    // Components uppercase first letter
    if name.chars().next().is_some_and(|c| c.is_uppercase()) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser};
    use oxc_span::SourceType;

    fn names(src: &str) -> Vec<String> {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(
            ret.diagnostics.is_empty(),
            "parse errors: {:?}",
            ret.diagnostics
        );
        detect_utilities(&ret.program)
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    #[test]
    fn plain_function_detected() {
        assert_eq!(
            names("function doOrNot(fn) { if (!ok) return; fn(); }"),
            vec!["doOrNot"]
        );
    }

    #[test]
    fn arrow_const_detected() {
        assert_eq!(names("const helper = (x) => x + 1;"), vec!["helper"]);
    }

    /// Parentheses and type assertions bind the function they wrap (#383).
    #[test]
    fn a_function_behind_an_assertion_is_detected() {
        assert_eq!(
            names(
                "const a = ((x) => x) as F;\nconst b = (function (x) { return x; }) satisfies F;\n\
                 const c = ((x) => x)!;"
            ),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn component_excluded() {
        assert!(names("function Counter() { return <div/>; }").is_empty());
        // #410: a `_` name calling a hook is the component detector's.
        assert!(names("function _Beacon() { useState(0); return null; }").is_empty());
        assert_eq!(names("function _fmt(x) { return x; }"), vec!["_fmt"]);
    }

    /// #464: a binding the program assigns may hold another function when it
    /// is called.
    #[test]
    fn a_binding_the_program_reassigns_is_no_utility() {
        assert_eq!(
            names(
                "let bump = (set) => {};\n\
                 bump = (set) => set(1);\n\
                 let tick = (n) => n;\n\
                 tick++;\n\
                 function keep(set) { return 1; }"
            ),
            vec!["keep"]
        );
    }

    #[test]
    fn hook_excluded() {
        assert!(names("function useThing() { return null; }").is_empty());
    }

    #[test]
    fn user_prefix_below_three_chars_is_utility() {
        // `use` alone or `usefoo` (no uppercase after) is not a hook by React rules.
        assert_eq!(names("function useful(x) { return x; }"), vec!["useful"]);
    }

    #[test]
    fn export_named_utility_detected() {
        assert_eq!(
            names("export function format(s) { return s; }"),
            vec!["format"]
        );
    }

    #[test]
    fn utility_that_returns_jsx_indirectly_is_component_not_utility() {
        // Function returning JSX treated as component, not utility.
        assert!(names("function widget() { return <div/>; }").is_empty());
    }
}
