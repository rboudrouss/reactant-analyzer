use oxc_ast::ast::*;

use super::Candidate;
use super::body_scan::scan_body;
use super::detector::{self, Classify, FnItem};
use super::react_wrappers::ReactWrappers;

/// A React component function detected in the AST, ready for lowering.
pub type ComponentCandidate<'a> = Candidate<'a>;

/// Detect all React component functions in `program`.
pub fn detect_components<'a>(program: &'a Program<'a>) -> Vec<ComponentCandidate<'a>> {
    let wrappers = ReactWrappers::of(program);
    detector::detect_fns(program, classify, Some(default), Some(&wrappers))
}

/// Every other top-level function an element may name: React renders it
/// where an element's type is it, whatever its body, so it is lowered as a
/// component the analysis runs only there
/// ([`ComponentIR::rendered_only`](crate::ir::component::ComponentIR::rendered_only)).
pub fn detect_rendered_only<'a>(program: &'a Program<'a>) -> Vec<ComponentCandidate<'a>> {
    detector::detect_fns(program, rendered_only, Some(default), None)
}

/// A function is a component iff React renders it as one — it is the
/// argument of a `memo` or `forwardRef` (#64), whatever its name and body —
/// or [`is_component`] accepts its name, body (for the JSX-return rule) and
/// return type (for the TS annotation rule).
fn classify(item: &FnItem) -> bool {
    item.wrapped.is_some() || is_component(item.name, &item.body.statements, item.return_type)
}

fn rendered_only(item: &FnItem) -> bool {
    !classify(item) && super::is_reference_name(item.name) && !super::is_hook_name(item.name)
}

/// `export default function App()` / `export default () => <.../>` — the most
/// common component shape —, and either through React's wrappers
/// (`export default memo(function App() {…})`, #64). Anonymous default exports
/// get the name `DefaultExport`.
fn default<'a>(
    exp: &'a ExportDefaultDeclaration<'a>,
    classify: Classify,
    wrappers: Option<&ReactWrappers>,
    out: &mut Vec<Candidate<'a>>,
) {
    let named = |func: &'a Function<'a>| {
        func.id
            .as_ref()
            .map(|id| id.name.as_str())
            .unwrap_or("DefaultExport")
    };
    match &exp.declaration {
        ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
            detector::consider_fn(func, Some(named(func)), None, None, classify, out);
        }
        ExportDefaultDeclarationKind::ArrowFunctionExpression(arrow) => {
            detector::consider_arrow("DefaultExport", arrow, None, None, classify, out);
        }
        other => {
            let Some(w) = other
                .as_expression()
                .and_then(|e| wrappers.and_then(|w| w.peel(e)))
            else {
                return;
            };
            let name = match w.inner {
                Expression::FunctionExpression(func) => named(func),
                _ => "DefaultExport",
            };
            detector::consider_fn_expr(name, w.inner, None, Some(w.call), classify, out);
        }
    }
}

// ── Detection rules ────────────────────────────────────────────────────────────

pub(super) fn is_component(
    name: &str,
    stmts: &[Statement],
    return_type: Option<&TSTypeAnnotation>,
) -> bool {
    // Rule 1: `use` prefix → hook, never a component
    if name.starts_with("use") {
        return false;
    }
    // A component is rendered by its name only when the JSX transform reads
    // the name as a reference (#410): `_Item` and `$Item` may be components.
    if !super::is_reference_name(name) {
        return false;
    }
    let facts = scan_body(stmts);
    // Rule 2: it creates JSX — returned on some path, handed to a call
    // (`createPortal`), held in an array, or produced by a callback
    // (`items.map(i => <li/>)`), wherever the statement sits (#178).
    if facts.jsx {
        return true;
    }
    // Rule 3: TypeScript component type annotation on the return type
    if let Some(ann) = return_type
        && ts_type_is_component(&ann.type_annotation)
    {
        return true;
    }
    // Rule 4: it calls a React hook (#122). The Rules of Hooks read backwards
    // — nothing but a component or a custom hook may call one, and rule 1 has
    // already excluded custom hooks by name. This is what finds a component
    // that returns `null` on every path: an analytics mount, a portal host, a
    // keyboard-shortcut registrar. Those are exactly where lifecycle bugs live,
    // and before this rule they were not lowered at all.
    facts.hook_call
}

// ── TypeScript annotation check ───────────────────────────────────────────────

fn ts_type_is_component(ty: &TSType) -> bool {
    match ty {
        TSType::TSTypeReference(tr) => ts_type_name_is_component(&tr.type_name),
        _ => false,
    }
}

fn ts_type_name_is_component(name: &TSTypeName) -> bool {
    match name {
        TSTypeName::QualifiedName(qn) => {
            let right = qn.right.name.as_str();
            let left = match &qn.left {
                TSTypeName::IdentifierReference(id) => id.name.as_str(),
                _ => return false,
            };
            matches!(
                (left, right),
                ("React", "FC")
                    | ("React", "FunctionComponent")
                    | ("React", "ReactElement")
                    | ("React", "ReactNode")
                    | ("JSX", "Element")
            )
        }
        TSTypeName::IdentifierReference(id) => {
            matches!(
                id.name.as_str(),
                "ReactElement" | "FC" | "FunctionComponent"
            )
        }
        TSTypeName::ThisExpression(_) => false,
    }
}

// ── DOM-typed props ───────────────────────────────────────────────────────────

/// Names of props whose declared TypeScript type is a DOM interface
/// (`canvas: HTMLCanvasElement`). Looks through the props parameter's
/// annotation: inline type literal, or a same-file `type`/`interface`
/// declaration referenced by name. Cross-file props types are not resolved —
/// missing an exemption only costs a Warning-level advice, never a hidden bug.
pub fn collect_dom_props(
    params: &FormalParameters,
    program: &Program,
) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let Some(first) = params.items.first() else {
        return out;
    };
    let Some(ann) = &first.type_annotation else {
        return out;
    };
    match &ann.type_annotation {
        TSType::TSTypeLiteral(lit) => collect_dom_members(&lit.members, &mut out),
        TSType::TSTypeReference(tr) => {
            if let TSTypeName::IdentifierReference(id) = &tr.type_name {
                resolve_dom_members(program, id.name.as_str(), &mut out);
            }
        }
        _ => {}
    }
    out
}

/// Find a same-file `type X = {…}` / `interface X {…}` and collect its
/// DOM-typed members.
fn resolve_dom_members(program: &Program, name: &str, out: &mut std::collections::HashSet<String>) {
    for stmt in &program.body {
        let decl = match stmt {
            Statement::TSTypeAliasDeclaration(d) => Some(TypeDecl::Alias(d)),
            Statement::TSInterfaceDeclaration(d) => Some(TypeDecl::Interface(d)),
            Statement::ExportNamedDeclaration(exp) => match &exp.declaration {
                Some(Declaration::TSTypeAliasDeclaration(d)) => Some(TypeDecl::Alias(d)),
                Some(Declaration::TSInterfaceDeclaration(d)) => Some(TypeDecl::Interface(d)),
                _ => None,
            },
            _ => None,
        };
        match decl {
            Some(TypeDecl::Alias(d)) if d.id.name == name => {
                if let TSType::TSTypeLiteral(lit) = &d.type_annotation {
                    collect_dom_members(&lit.members, out);
                }
                return;
            }
            Some(TypeDecl::Interface(d)) if d.id.name == name => {
                collect_dom_members(&d.body.body, out);
                return;
            }
            _ => {}
        }
    }
}

enum TypeDecl<'a, 'b> {
    Alias(&'b TSTypeAliasDeclaration<'a>),
    Interface(&'b TSInterfaceDeclaration<'a>),
}

fn collect_dom_members(members: &[TSSignature], out: &mut std::collections::HashSet<String>) {
    for m in members {
        if let TSSignature::TSPropertySignature(p) = m
            && let Some(key) = static_key_name(&p.key)
            && let Some(ann) = &p.type_annotation
            && ts_type_is_dom(&ann.type_annotation)
        {
            out.insert(key);
        }
    }
}

fn static_key_name(key: &PropertyKey) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.to_string()),
        PropertyKey::StringLiteral(s) => Some(s.value.to_string()),
        _ => None,
    }
}

fn ts_type_is_dom(ty: &TSType) -> bool {
    if let TSType::TSTypeReference(tr) = ty
        && let TSTypeName::IdentifierReference(id) = &tr.type_name
    {
        let n = id.name.as_str();
        return ((n.starts_with("HTML") || n.starts_with("SVG")) && n.ends_with("Element"))
            || matches!(
                n,
                "Element" | "HTMLElement" | "SVGElement" | "Node" | "EventTarget" | "Document"
            );
    }
    false
}

// ── Tests ─────────────────────────────────────────────────────────────────────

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
        detect_components(&ret.program)
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    fn rendered_only_names(src: &str) -> Vec<String> {
        let alloc = Allocator::default();
        let ret = Parser::new(&alloc, src, SourceType::tsx())
            .with_options(ParseOptions::default())
            .parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        detect_rendered_only(&ret.program)
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    /// #492: React renders any function an element's type is. One whose
    /// body gives no sign is a component the analysis runs only there; the
    /// ones the body proves, a hook, a host-tag name and a reassigned binding
    /// are not among them.
    #[test]
    fn a_reference_named_function_with_no_sign_is_rendered_only() {
        let src = "function SeenCalls({ api }) { api.tick(); return null; }\n\
                   const _Loud = (p) => { p.onPick(1); return null; };\n\
                   export default function Wrap({ children }) { return children; }\n\
                   function Shown() { return <i/>; }\n\
                   function Mount() { useEffect(() => {}); return null; }\n\
                   function useThing() { return null; }\n\
                   function helper(f) { f(); }\n\
                   let Moved = () => null;\n\
                   Moved = Other;";
        assert_eq!(rendered_only_names(src), vec!["SeenCalls", "_Loud", "Wrap"]);
        assert_eq!(names(src), vec!["Shown", "Mount"]);
    }

    #[test]
    fn fn_declaration_with_jsx() {
        assert_eq!(
            names("function Counter() { return <div/>; }"),
            vec!["Counter"]
        );
    }

    #[test]
    fn hook_excluded() {
        assert!(names("function useCount() { return <div/>; }").is_empty());
    }

    /// #464: a binding the program assigns may hold another function when it
    /// is rendered: it is no component, through a wrapper or not.
    #[test]
    fn a_binding_the_program_reassigns_is_no_component() {
        assert_eq!(
            names(
                "import { memo } from 'react';\n\
                 let A = () => <i/>;\n\
                 A = Other;\n\
                 let B = memo(() => <i/>);\n\
                 function swap() { B = Other; }\n\
                 function C() { return <i/>; }\n\
                 [C] = [Other];\n\
                 let D = () => <i/>;\n\
                 D ||= Other;\n\
                 let F = () => <i/>;\n\
                 ({ F } = o);\n\
                 let G = () => <i/>;\n\
                 for (G of gs) {}\n\
                 let H = () => <i/>;\n\
                 (H as any) = Other;\n\
                 let I = () => <i/>;\n\
                 I! = Other;\n\
                 const E = () => <i/>;"
            ),
            vec!["E"]
        );
    }

    /// #464: a name a function's own scope binds is that scope's binding,
    /// whatever it assigns.
    #[test]
    fn assigning_a_same_named_local_leaves_the_component() {
        assert_eq!(
            names(
                "function A() { return <i/>; }\n\
                 function B() { return <i/>; }\n\
                 function C() { return <i/>; }\n\
                 function D() { return <i/>; }\n\
                 function f(A) { A = 1; }\n\
                 function g() { B = 1; var B; }\n\
                 function h() { { let C; C = 1; } }\n\
                 function k() { try {} catch (D) { D = 1; } }"
            ),
            vec!["A", "B", "C", "D"]
        );
    }

    /// #122: a component that returns `null` on every path yields no JSX and
    /// carries no TS annotation, so rules 2 and 3 both miss it. It calls hooks,
    /// which nothing but a component or a custom hook may do — and rule 1 has
    /// already excluded custom hooks by name.
    #[test]
    fn always_null_component_is_detected_by_its_hook_calls() {
        assert_eq!(
            names(
                "function Beacon({ id }) { \
                   const [n, setN] = useState(0); \
                   useEffect(() => { track(id, n); }, [id, n]); \
                   return null; \
                 }"
            ),
            vec!["Beacon"]
        );
    }

    /// The rule must not swallow ordinary helpers: calling something whose name
    /// merely starts with `use` is not calling a hook, and holding a component
    /// literal is not being one.
    #[test]
    fn rule_four_does_not_widen_past_real_hook_calls() {
        assert!(names("function Helper() { return user(1); }").is_empty());
        assert!(names("function Helper() { return usable(1); }").is_empty());
        // A nested body is not this function's hook call.
        assert!(
            names("function Helper() { return () => { useState(0); }; }").is_empty(),
            "a hook inside a nested closure must not make the outer function a component"
        );
    }

    /// `React.useState(…)` and any namespace import of the same shape.
    #[test]
    fn a_namespaced_hook_call_counts() {
        assert_eq!(
            names("function Beacon() { React.useEffect(() => {}, []); return null; }"),
            vec!["Beacon"]
        );
    }

    #[test]
    fn lowercase_excluded() {
        assert!(names("function helper() { return <div/>; }").is_empty());
    }

    /// #410: `<_Item/>` and `<$item/>` render the binding, so a name the JSX
    /// transform reads as a reference may be a component.
    #[test]
    fn a_name_starting_with_underscore_or_dollar_may_be_a_component() {
        assert_eq!(
            names(
                "function _Item() { return <div/>; }\n\
                 const $item = () => { useState(0); return null; };"
            ),
            vec!["_Item", "$item"]
        );
    }

    #[test]
    fn arrow_expression_body() {
        assert_eq!(
            names("const Button = () => <button>ok</button>;"),
            vec!["Button"]
        );
    }

    #[test]
    fn arrow_block_body() {
        assert_eq!(
            names("const Card = () => { return <div/>; };"),
            vec!["Card"]
        );
    }

    #[test]
    fn export_default_fn() {
        assert_eq!(
            names("export default function App() { return <main/>; }"),
            vec!["App"]
        );
    }

    #[test]
    fn export_named_fn() {
        assert_eq!(
            names("export function Header() { return <header/>; }"),
            vec!["Header"]
        );
    }

    #[test]
    fn export_default_anonymous_arrow() {
        // Anonymous default-export arrow component → named `DefaultExport`
        // (the `export default` arrow path, handled per-detector on top of the
        // shared walker).
        assert_eq!(names("export default () => <div/>;"), vec!["DefaultExport"]);
    }

    #[test]
    fn conditional_jsx_return() {
        let src = "function Comp({ ok }) { if (ok) return <div/>; return null; }";
        assert_eq!(names(src), vec!["Comp"]);
    }

    #[test]
    fn ts_react_fc_annotation() {
        // Rule 3: component type annotation, no JSX in body
        let src = "function Stub(): React.ReactElement { return null as any; }";
        assert_eq!(names(src), vec!["Stub"]);
    }

    #[test]
    fn var_react_fc_annotation() {
        let src = "const Stub: React.FC = () => null as any;";
        assert_eq!(names(src), vec!["Stub"]);
    }

    /// #64: the function React's `memo` / `forwardRef` wraps is a component
    /// under its binding's name (the default export's under its own, or
    /// `DefaultExport`), whatever its body; a wrapper of a name adds none
    /// (it is a re-export, `module_facts`), nor does a program's `memo`.
    #[test]
    fn a_wrapped_function_is_a_component() {
        let src = "import React, { memo, forwardRef } from 'react';\n\
                   export const A = memo(function Inner() { return null; });\n\
                   const B = React.forwardRef<HTMLDivElement, P>((p, r) => null);\n\
                   const C = memo(forwardRef((p, r) => <i/>), (a, b) => true);\n\
                   function D() { return <b/>; }\n\
                   const E = memo(D);\n\
                   export default memo(function Page() { return null; });";
        assert_eq!(names(src), vec!["A", "B", "C", "D", "Page"]);
        assert_eq!(
            names("import { memo } from 'react'; export default memo(() => null);"),
            vec!["DefaultExport"]
        );
        assert!(names("function memo(f) { return f; }\nconst A = memo(() => null);").is_empty());
    }
}
