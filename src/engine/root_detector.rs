use std::collections::HashSet;
use std::sync::Arc;

use crate::{
    engine::{
        component_registry::ComponentRegistry,
        hook_registry::{HookKey, HookRegistry},
    },
    ir::{
        ComponentId, ElementTarget,
        cfg::CFG,
        component::ComponentIR,
        expr::{ElementOrigin, Expr},
        hooks::HookEntry,
        types::Symbol,
    },
};

/// One `<Child/>` a body instantiates: how the callee was written, and what
/// the call site's own file proved it names (`None` when the file neither
/// declares nor imports it).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CompAppRef {
    pub name: Symbol,
    pub origin: Option<Arc<ElementOrigin>>,
}

impl CompAppRef {
    /// The components the reference may instantiate
    /// ([`crate::ir::ComponentTable::element`]): the one it settles to, every
    /// component of that name when it is ambiguous, none when it is imported
    /// from code the analysis does not see (#389) or leads to no component.
    pub(crate) fn candidates(&self, table: &crate::ir::ComponentTable) -> Vec<ComponentId> {
        match table.element(&self.name, self.origin.as_deref()) {
            ElementTarget::Component(id) => vec![id],
            ElementTarget::Ambiguous => table.ids_named(&self.name).collect(),
            ElementTarget::Unseen | ElementTarget::Unresolved | ElementTarget::Value => Vec::new(),
        }
    }
}

/// Strategy for selecting root components (entry points for top-down analysis).
pub enum RootStrategy {
    /// Default: components that do not appear in any `CompApp` node.
    Heuristic,
    /// `--all-roots`: every component analyzed as a root (props = ⊤ if not inlined).
    AllComponents,
    /// `--entry Foo,Bar`: explicit list. A bare `Foo` makes every `(file, name)`
    /// entry called `Foo` a root; the qualified `Foo@src/a/Foo.tsx` form — what
    /// [`crate::ir::ComponentTable::display_name`] mints for a collision, and
    /// what the report prints back — selects exactly one.
    Explicit(Vec<Symbol>),
}

/// The components an `--entry` name selects.
///
/// One function so the root set and [`RootStrategy::unmatched`] cannot disagree
/// about what "matches" means. A qualified `Foo@file` names one component; a
/// bare `Foo` names every component written `Foo`, since the user asking for
/// "the Foo entry point" of a project with two of them means both.
fn explicit_matches(registry: &ComponentRegistry, name: &Symbol) -> Vec<ComponentId> {
    let table = registry.table();
    if name.contains('@') {
        return table.resolve_display_name(name).into_iter().collect();
    }
    table.ids_named(name).collect()
}

impl RootStrategy {
    /// The root components to analyse, by [`ComponentId`] so distinct files
    /// defining the same name are each analysed.
    pub fn detect(&self, registry: &ComponentRegistry, hooks: &HookRegistry) -> Vec<ComponentId> {
        match self {
            RootStrategy::Heuristic => {
                // A reference the lowering resolved rules out exactly one
                // component; one it did not rules out every component of that
                // name, because any of them could be the one meant. Marking by
                // name alone made an aliased or renamed callee (`<Panel/>` for
                // `Widget`) leave its target looking unreferenced, so the
                // target was analysed a second time as a root and that pass
                // overwrote the precise result its parent had produced (#7).
                // The bodies of the custom hooks a component calls are its
                // body too, once expanded: an element a hook builds (`const
                // { XModal } = useXModal()`, the modal a `useCallback` of the
                // hook renders) is a reference of every component that calls
                // it (#392). A component referenced only so and never reached
                // is still analysed, unreached (phase 2).
                let mut refs: HashSet<CompAppRef> = HashSet::new();
                let mut seen: HashSet<HookKey> = HashSet::new();
                for comp in registry.all_components() {
                    collect_compapp_in_component(comp, &mut refs);
                    collect_called_hooks(&comp.hooks, hooks, &mut seen, &mut refs);
                }
                let table = registry.table();
                let mut referenced: HashSet<ComponentId> = HashSet::new();
                // A reference nothing settles may mean every component of
                // that name, so none of them is provably a root.
                for r in &refs {
                    referenced.extend(r.candidates(table));
                }
                registry
                    .own_entries()
                    .filter(|id| !referenced.contains(id))
                    .collect()
            }
            RootStrategy::AllComponents => registry.own_entries().collect(),
            RootStrategy::Explicit(names) => {
                let mut ids: Vec<ComponentId> = names
                    .iter()
                    .flat_map(|name| explicit_matches(registry, name))
                    .collect();
                ids.sort();
                ids.dedup();
                ids
            }
        }
    }

    /// The `--entry` names that select no component at all.
    ///
    /// A typo used to match nothing and silently collapse the run to
    /// intra-component analysis, costing every cross-component finding with no
    /// warning — so the caller reports these rather than analysing a set the
    /// user never asked for. Only `Explicit` can be wrong this way.
    pub fn unmatched(&self, registry: &ComponentRegistry) -> Vec<Symbol> {
        match self {
            RootStrategy::Explicit(names) => names
                .iter()
                .filter(|name| explicit_matches(registry, name).is_empty())
                .cloned()
                .collect(),
            RootStrategy::Heuristic | RootStrategy::AllComponents => Vec::new(),
        }
    }
}

fn collect_compapp_in_component(comp: &ComponentIR, out: &mut HashSet<CompAppRef>) {
    collect_compapp_refs(&comp.render_cfg, &comp.hooks, out);
}

/// The references of every custom hook `entries` call, and of the hooks
/// those call in turn, each resolved as its expansion resolves it
/// ([`HookRegistry::resolve_call`]) and walked once (`seen`).
fn collect_called_hooks(
    entries: &[HookEntry],
    hooks: &HookRegistry,
    seen: &mut HashSet<HookKey>,
    out: &mut HashSet<CompAppRef>,
) {
    for entry in entries {
        let HookEntry::Custom {
            name,
            import_source,
            resolved_file,
            callee,
            ..
        } = entry
        else {
            continue;
        };
        let Some(hook) = hooks.resolve_call(
            name,
            *callee,
            import_source.as_deref(),
            resolved_file.as_deref(),
        ) else {
            continue;
        };
        if !seen.insert((hook.file.clone(), hook.name.clone())) {
            continue;
        }
        collect_compapp_refs(&hook.body_cfg, &hook.hooks, out);
        collect_called_hooks(&hook.hooks, hooks, seen, out);
    }
}

/// Every component this body syntactically instantiates — the render CFG plus
/// every hook body, nested `FnLit`s included.
///
/// A *syntactic* over-approximation of "may render", which is what both
/// consumers want: root detection reads it as "referenced, so not a root", and
/// the context-consumer relation reads it as "an unreached component may be a
/// parent here, so the ancestry is not complete" (#115). Each row keeps both
/// the written name and the resolved origin, because those two consumers need
/// different projections of the same walk.
pub(crate) fn collect_compapp_refs(cfg: &CFG, hooks: &[HookEntry], out: &mut HashSet<CompAppRef>) {
    collect_compapp_in_cfg(cfg, out);
    for hook in hooks {
        match hook {
            HookEntry::Effect { body_cfg, .. }
            | HookEntry::Memo { body_cfg, .. }
            | HookEntry::Callback { body_cfg, .. }
            | HookEntry::Handler { body_cfg, .. } => {
                collect_compapp_in_cfg(body_cfg, out);
            }
            _ => {}
        }
    }
}

fn collect_compapp_in_cfg(cfg: &CFG, out: &mut HashSet<CompAppRef>) {
    cfg.for_each_expr(&mut |e| collect_compapp_in_expr(e, out));
}

fn collect_compapp_in_expr(expr: &Expr, out: &mut HashSet<CompAppRef>) {
    match expr {
        // An element whose name a scope binds instantiates each name its
        // binding aliases, and no component by its own name (#392).
        Expr::CompApp { name, origin, .. } => {
            for (name, origin) in ElementOrigin::named(name, origin.as_ref()) {
                out.insert(CompAppRef {
                    name: name.clone(),
                    origin: origin.cloned(),
                });
            }
        }
        // `for_each_child` does not cross `FnLit`; render helpers can still
        // instantiate components, so descend into the body CFG explicitly.
        Expr::FnLit { body_cfg, .. } => collect_compapp_in_cfg(body_cfg, out),
        _ => {}
    }
    // Structural descent (a no-op on `FnLit`, whose body was handled above).
    expr.for_each_child(&mut |c| collect_compapp_in_expr(c, out));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::ComponentRegistry,
        ir::{
            cfg::{BasicBlock, CFG, Terminator},
            component::ComponentIR,
            expr::{Expr, Prim},
        },
    };

    fn trivial_cfg() -> CFG {
        crate::test_support::single_block_cfg(vec![])
    }

    fn component(name: &str) -> ComponentIR {
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: name.to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: trivial_cfg(),
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    }

    fn component_rendering_child(name: &str, child: &str) -> ComponentIR {
        let mut blocks = std::collections::BTreeMap::new();
        blocks.insert(
            0,
            BasicBlock {
                id: 0,
                stmts: vec![],
                term: Terminator::Return(
                    Expr::CompApp {
                        name: child.to_string(),
                        props: Box::new(Expr::Lit(Prim::Null)),
                        span: None,
                        origin: None,
                        value: None,
                    },
                    None,
                ),
            },
        );
        ComponentIR {
            file: std::path::PathBuf::new(),
            name: name.to_string(),
            param: "props".to_string(),
            dom_props: Default::default(),
            render_cfg: CFG {
                entry: 0,
                blocks,
                edges: vec![],
                constructs: true,
            },
            hooks: vec![],
            hook_provenance: vec![],
            module_consts: Default::default(),
            ref_passing: Default::default(),
            rendered_only: false,
        }
    }

    fn registry(comps: Vec<ComponentIR>) -> ComponentRegistry {
        ComponentRegistry::from_components(comps)
    }

    /// The roots' names, read back through the registry that minted their
    /// ids — the only place an id becomes a name.
    fn names(reg: &ComponentRegistry, ids: &[crate::ir::ComponentId]) -> Vec<String> {
        let mut out: Vec<String> = ids
            .iter()
            .filter_map(|id| reg.table().name(*id))
            .map(str::to_string)
            .collect();
        out.sort();
        out
    }

    #[test]
    fn heuristic_leaf_component_is_root() {
        // App has no parent → root
        let reg = registry(vec![component("App")]);
        let roots = RootStrategy::Heuristic.detect(&reg, &HookRegistry::new());
        assert_eq!(names(&reg, &roots), vec!["App".to_string()]);
    }

    #[test]
    fn heuristic_child_not_root() {
        // Parent renders Child → Child not a root, Parent is
        let reg = registry(vec![
            component_rendering_child("Parent", "Child"),
            component("Child"),
        ]);
        let roots = RootStrategy::Heuristic.detect(&reg, &HookRegistry::new());
        assert_eq!(names(&reg, &roots), vec!["Parent".to_string()]);
    }

    /// An element a custom hook builds is a reference of the component that
    /// calls the hook, through hooks that call hooks too (#392): its child
    /// is no root, whose pass with unknown props would replace the result
    /// the caller produced.
    #[test]
    fn a_child_a_called_hook_renders_is_not_a_root() {
        let hook = |name: &str, body: CFG, hooks: Vec<HookEntry>| crate::ir::hook_ir::HookIR {
            file: std::path::PathBuf::new(),
            name: name.to_string(),
            params: vec![],
            param_defaults: vec![],
            body_cfg: body,
            hooks,
            hook_provenance: vec![],
            alias_of: None,
            body_file: None,
        };
        let call = |name: &str| HookEntry::Custom {
            label: 0,
            name: name.to_string(),
            args: vec![],
            deps: crate::ir::hooks::DepsArg::Absent,
            binding: None,
            import_source: None,
            resolved_file: None,
            callee: Default::default(),
            span: None,
        };
        let modal = component_rendering_child("useModalBody", "Modal").render_cfg;
        let hooks = HookRegistry::from_hooks(vec![
            hook("useModal", trivial_cfg(), vec![call("useModalInner")]),
            hook("useModalInner", modal, vec![]),
        ]);
        let mut app = component("App");
        app.hooks = vec![call("useModal")];
        let reg = registry(vec![app, component("Modal")]);
        assert_eq!(
            names(&reg, &RootStrategy::Heuristic.detect(&reg, &hooks)),
            vec!["App".to_string()]
        );
        // A hook no component calls references nothing.
        let reg = registry(vec![component("App"), component("Modal")]);
        assert_eq!(
            names(&reg, &RootStrategy::Heuristic.detect(&reg, &hooks)),
            vec!["App".to_string(), "Modal".to_string()]
        );
    }

    #[test]
    fn heuristic_multiple_roots() {
        // A renders B; C renders nothing → both A and C are roots
        let reg = registry(vec![
            component_rendering_child("A", "B"),
            component("B"),
            component("C"),
        ]);
        let roots = RootStrategy::Heuristic.detect(&reg, &HookRegistry::new());
        assert_eq!(names(&reg, &roots), vec!["A".to_string(), "C".to_string()]);
    }

    /// #492: a function React renders only where an element names it runs
    /// only there, under every strategy but an explicit entry.
    #[test]
    fn a_rendered_only_component_is_never_a_root_of_its_own() {
        let mut quiet = component("Quiet");
        quiet.rendered_only = true;
        let reg = registry(vec![component("App"), quiet]);
        for strategy in [RootStrategy::Heuristic, RootStrategy::AllComponents] {
            let roots = strategy.detect(&reg, &HookRegistry::new());
            assert_eq!(names(&reg, &roots), vec!["App".to_string()]);
        }
        let roots =
            RootStrategy::Explicit(vec!["Quiet".to_string()]).detect(&reg, &HookRegistry::new());
        assert_eq!(names(&reg, &roots), vec!["Quiet".to_string()]);
    }

    #[test]
    fn all_components_returns_everything() {
        let reg = registry(vec![component("X"), component("Y"), component("Z")]);
        let roots = RootStrategy::AllComponents.detect(&reg, &HookRegistry::new());
        assert_eq!(
            names(&reg, &roots),
            vec!["X".to_string(), "Y".to_string(), "Z".to_string()]
        );
    }

    #[test]
    fn explicit_returns_named() {
        let reg = registry(vec![component("A"), component("B"), component("C")]);
        let roots =
            RootStrategy::Explicit(vec!["B".to_string()]).detect(&reg, &HookRegistry::new());
        assert_eq!(names(&reg, &roots), vec!["B".to_string()]);
        assert!(
            RootStrategy::Explicit(vec!["B".to_string()])
                .unmatched(&reg)
                .is_empty()
        );
    }

    /// A name matching nothing selects no root, which collapses the run to
    /// intra-component analysis. It has to be reportable, not silent.
    #[test]
    fn explicit_reports_a_name_that_matches_nothing() {
        let reg = registry(vec![component("A")]);
        let strategy = RootStrategy::Explicit(vec!["A".to_string(), "Nope".to_string()]);
        assert_eq!(strategy.unmatched(&reg), vec!["Nope".to_string()]);
        assert_eq!(
            names(&reg, &strategy.detect(&reg, &HookRegistry::new())),
            vec!["A".to_string()]
        );
    }

    /// The qualified form is what the report prints back for a collision, so it
    /// has to select the one component it names — and only it.
    #[test]
    fn explicit_accepts_the_qualified_display_name() {
        let mut a = component("Widget");
        a.file = std::path::PathBuf::from("a/Widget.tsx");
        let mut b = component("Widget");
        b.file = std::path::PathBuf::from("b/Widget.tsx");
        let reg = registry(vec![a, b]);

        let key = ("a/Widget.tsx".into(), "Widget".to_string());
        let display = reg.table().display_name(reg.id(&key).unwrap()).unwrap();
        let strategy = RootStrategy::Explicit(vec![display]);
        assert!(strategy.unmatched(&reg).is_empty());
        assert_eq!(
            strategy.detect(&reg, &HookRegistry::new()),
            vec![reg.id(&key).unwrap()]
        );

        assert_eq!(
            RootStrategy::Explicit(vec!["Widget@nowhere.tsx".to_string()]).unmatched(&reg),
            vec!["Widget@nowhere.tsx".to_string()],
            "a qualified name pointing at no file must not pass silently"
        );
    }

    #[test]
    fn heuristic_no_components_returns_empty() {
        let reg = registry(vec![]);
        assert!(
            RootStrategy::Heuristic
                .detect(&reg, &HookRegistry::new())
                .is_empty()
        );
    }
}
