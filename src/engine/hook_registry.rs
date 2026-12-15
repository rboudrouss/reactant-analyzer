use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::ir::component::ComponentIR;
use crate::ir::hooks::{HookCallee, HookEntry};
use crate::ir::module::{ModuleTable, ReExportGraph, ValueRef};
use crate::ir::{hook_ir::HookIR, types::Symbol};
use crate::registry::{ByName, KeyedRegistry};

/// Key for [`HookRegistry`]: `(file, name)`. Two hooks named `useData`
/// in different files coexist without overwriting.
pub type HookKey = (PathBuf, Symbol);

/// Maps `(file, name)` pairs to lowered `HookIR`. Built once from all parsed
/// files before program analysis begins.
#[derive(Debug, Default)]
pub struct HookRegistry {
    hooks: KeyedRegistry<HookIR>,
    /// The program's re-exports: how an import of a barrel reaches the file
    /// that defines the hook.
    re_exports: ReExportGraph,
    /// The hooks every read of which is a call the expansion splices
    /// ([`Self::with_spliced_calls`]).
    spliced_only: HashSet<HookKey>,
}

impl HookRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_hooks(hooks: Vec<HookIR>) -> Self {
        Self {
            hooks: KeyedRegistry::from_keyed(
                hooks
                    .into_iter()
                    .map(|h| ((h.file.clone(), h.name.clone()), h)),
            ),
            re_exports: ReExportGraph::default(),
            spliced_only: HashSet::new(),
        }
    }

    /// Follow imports of a barrel through `re_exports` ([`Self::resolve_call`]).
    pub fn with_re_exports(mut self, re_exports: ReExportGraph) -> Self {
        self.re_exports = re_exports;
        self
    }

    /// Settle the hooks the program calls only by calls the expansion
    /// splices (#296): as many reads of the hook in `table` as calls of it,
    /// resolved as [`Self::resolve_call`] resolves them, in `components` and
    /// in hooks themselves so called, the recursion guard's cycles aside.
    /// Any other read — an alias, a member, an argument, a call in a body no
    /// expansion runs, a whole-file import — may be a call with arguments no
    /// splice sees.
    pub fn with_spliced_calls(mut self, table: &ModuleTable, components: &[ComponentIR]) -> Self {
        let hook_named = |f: &Path, n: &str| self.hooks.contains(&(f.to_path_buf(), n.to_string()));
        let mut reads: HashMap<HookKey, usize> = HashMap::new();
        let mut whole: Vec<PathBuf> = Vec::new();
        for path in table.paths() {
            for r in table.facts(path).map_or(&[][..], |f| &f.reads) {
                match r {
                    ValueRef::Named(file, name) => {
                        if let Some(key) = self.re_exports.origin(file, name, &hook_named) {
                            *reads.entry(key).or_default() += 1;
                        }
                    }
                    ValueRef::File(file) => whole.push(file.clone()),
                }
            }
        }
        let mut whole_files: HashSet<PathBuf> = HashSet::new();
        while let Some(file) = whole.pop() {
            if whole_files.insert(file.clone())
                && let Some(re) = table.facts(&file).map(|f| &f.re_exports)
            {
                whole.extend(re.named.iter().map(|(_, f, _)| f.clone()));
                whole.extend(re.star.iter().cloned());
                whole.extend(re.own_default.iter().map(|(f, _)| f.clone()));
            }
        }

        let hook_keys: HashSet<HookKey> = self.hooks.all_keys().into_iter().collect();
        let mut holders: Vec<(Option<HookKey>, &[HookEntry])> = components
            .iter()
            .filter(|c| !hook_keys.contains(&(c.file.clone(), c.name.clone())))
            .map(|c| (None, &c.hooks[..]))
            .collect();
        holders.extend(
            hook_keys
                .iter()
                .filter_map(|k| self.hooks.get(k).map(|h| (Some(k.clone()), &h.hooks[..]))),
        );
        let mut calls: Vec<(Option<HookKey>, HookKey)> = Vec::new();
        for (holder, entries) in holders {
            for entry in entries {
                if let HookEntry::Custom {
                    name,
                    callee,
                    import_source,
                    resolved_file,
                    ..
                } = entry
                    && *callee != HookCallee::Unseen
                    && let Some(to) = self.resolve_call(
                        name,
                        *callee,
                        import_source.as_deref(),
                        resolved_file.as_deref(),
                    )
                {
                    calls.push((holder.clone(), (to.file.clone(), to.name.clone())));
                }
            }
        }

        let mut open: HashSet<HookKey> = hook_keys
            .iter()
            .filter(|k| whole_files.contains(&k.0) || on_cycle(k, &calls))
            .cloned()
            .collect();
        loop {
            let mut spliced: HashMap<&HookKey, usize> = HashMap::new();
            for (holder, to) in &calls {
                if holder.as_ref().is_none_or(|h| !open.contains(h)) {
                    *spliced.entry(to).or_default() += 1;
                }
            }
            let newly: Vec<HookKey> = hook_keys
                .iter()
                .filter(|k| !open.contains(*k))
                .filter(|k| {
                    spliced.get(k).copied().unwrap_or(0) != reads.get(*k).copied().unwrap_or(0)
                })
                .cloned()
                .collect();
            if newly.is_empty() {
                break;
            }
            open.extend(newly);
        }
        self.spliced_only = hook_keys.difference(&open).cloned().collect();
        self
    }

    /// Every call of `hook` in the program is one the expansion splices: an
    /// argument a call omits is `undefined` there and nowhere else (#296).
    pub fn spliced_only(&self, hook: &HookIR) -> bool {
        self.spliced_only
            .contains(&(hook.file.clone(), hook.name.clone()))
    }

    /// Primary lookup: by `(file, name)`.
    pub fn get(&self, key: &HookKey) -> Option<&HookIR> {
        self.hooks.get(key)
    }

    /// The body a custom hook call runs, or `None` when the call's own import
    /// does not settle one (#226).
    ///
    /// - resolved to a file: that file's hook, else the definition its
    ///   re-export chain leads to — never a same-named hook elsewhere;
    /// - imported from a specifier the resolver could not map (`import_source`
    ///   set): `None`, for the `SummaryRegistry` or ⊤ — a homonym in the
    ///   walked tree is not the package's hook;
    /// - no import at all: the one hook of that name in the program, the
    ///   name-only fallback ADR-013 accepts — `None` when several files
    ///   define it, since nothing says which is meant (#389).
    ///
    /// The same rule as [`crate::engine::ComponentRegistry::resolve_child`].
    pub fn resolve_call(
        &self,
        name: &Symbol,
        callee: crate::ir::hooks::HookCallee,
        import_source: Option<&str>,
        resolved_file: Option<&Path>,
    ) -> Option<&HookIR> {
        match (resolved_file, import_source) {
            (Some(file), _) => {
                let defines =
                    |f: &Path, n: &str| self.hooks.contains(&(f.to_path_buf(), n.to_string()));
                let asked = match callee {
                    crate::ir::hooks::HookCallee::Default => "default",
                    _ => name.as_str(),
                };
                let key = self.re_exports.origin(file, asked, &defines)?;
                self.hooks.get(&key)
            }
            (None, Some(_)) => None,
            (None, None) => match self.hooks.by_name(name) {
                ByName::One(key) => self.hooks.get(key),
                ByName::None | ByName::Several => None,
            },
        }
    }

    /// Legacy lookup by name only returns the first match (sorted) when
    /// multiple files define a hook with the same name. Use [`Self::get`]
    /// when the caller knows which file the lookup belongs to.
    #[doc(hidden)]
    pub fn get_by_name(&self, name: &Symbol) -> Option<&HookIR> {
        self.hooks.get_by_name(name)
    }

    pub fn all_keys(&self) -> Vec<HookKey> {
        self.hooks.all_keys()
    }

    pub fn all_names(&self) -> Vec<Symbol> {
        self.hooks.all_names()
    }
}

/// `key` reaches itself through the calls hooks make: the recursion guard
/// leaves the inner call unspliced.
fn on_cycle(key: &HookKey, calls: &[(Option<HookKey>, HookKey)]) -> bool {
    let mut seen: HashSet<&HookKey> = HashSet::new();
    let mut stack = vec![key];
    while let Some(at) = stack.pop() {
        for (_, to) in calls.iter().filter(|(h, _)| h.as_ref() == Some(at)) {
            if to == key {
                return true;
            }
            if seen.insert(to) {
                stack.push(to);
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::ir::hooks::HookCallee;
    use crate::ir::{cfg::CFG, hook_ir::HookIR};

    fn trivial_cfg() -> CFG {
        crate::test_support::single_block_cfg(vec![])
    }

    fn trivial_hook(name: &str) -> HookIR {
        HookIR {
            file: std::path::PathBuf::new(),
            name: name.to_string(),
            params: vec![],
            param_defaults: vec![],
            body_cfg: trivial_cfg(),
            hooks: vec![],
            hook_provenance: vec![],
            alias_of: None,
            body_file: None,
        }
    }

    #[test]
    fn from_hooks_and_get_by_name() {
        let reg = HookRegistry::from_hooks(vec![trivial_hook("useCounter")]);
        assert!(reg.get_by_name(&"useCounter".to_string()).is_some());
        assert!(reg.get_by_name(&"useUnknown".to_string()).is_none());
    }

    #[test]
    fn from_hooks_get_with_full_key() {
        let reg = HookRegistry::from_hooks(vec![trivial_hook("useCounter")]);
        let key = (std::path::PathBuf::new(), "useCounter".to_string());
        assert!(reg.get(&key).is_some());
    }

    #[test]
    fn empty_registry() {
        let reg = HookRegistry::new();
        assert!(reg.get_by_name(&"useX".to_string()).is_none());
    }

    fn hook_in(file: &str, name: &str) -> HookIR {
        let mut h = trivial_hook(name);
        h.file = PathBuf::from(file);
        h
    }

    /// #226: a package import the resolver could not map is not a homonym
    /// defined somewhere in the walked tree.
    #[test]
    fn an_unresolved_package_import_never_binds_by_name() {
        let reg = HookRegistry::from_hooks(vec![hook_in("/a/useThing.ts", "useThing")]);
        let name = "useThing".to_string();
        assert!(
            reg.resolve_call(&name, HookCallee::Named, Some("@pkg/x"), None)
                .is_none()
        );
        assert!(
            reg.resolve_call(&name, HookCallee::Named, None, None)
                .is_some(),
            "no import: the ADR-013 name fallback"
        );
    }

    /// #389: with no import, the name settles a hook only when one file
    /// defines it — never the first of several by path.
    #[test]
    fn an_unimported_name_binds_only_a_unique_hook() {
        let name = "useThing".to_string();
        let one = HookRegistry::from_hooks(vec![hook_in("/a/useThing.ts", "useThing")]);
        assert!(
            one.resolve_call(&name, HookCallee::Named, None, None)
                .is_some()
        );
        let two = HookRegistry::from_hooks(vec![
            hook_in("/a/useThing.ts", "useThing"),
            hook_in("/b/useThing.ts", "useThing"),
        ]);
        assert!(
            two.resolve_call(&name, HookCallee::Named, None, None)
                .is_none()
        );
        assert!(
            two.resolve_call(
                &name,
                HookCallee::Named,
                None,
                Some(Path::new("/b/useThing.ts"))
            )
            .is_some_and(|h| h.file == Path::new("/b/useThing.ts")),
            "an import still settles the collision"
        );
    }

    /// A resolved file that does not define the hook is followed through its
    /// re-exports only — not to the first same-named hook by path.
    #[test]
    fn a_resolved_file_is_followed_through_its_re_exports_only() {
        use crate::ir::ModuleFacts;
        use crate::ir::module::ReExports;
        let name = "useThing".to_string();
        let mut table = crate::ir::ModuleTable::default();
        table.insert(
            PathBuf::from("/lib/index.ts"),
            ModuleFacts {
                re_exports: ReExports {
                    star: vec![PathBuf::from("/lib/useThing.ts")],
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        let reg = HookRegistry::from_hooks(vec![
            hook_in("/a/useThing.ts", "useThing"),
            hook_in("/lib/useThing.ts", "useThing"),
        ])
        .with_re_exports(table.re_export_graph());
        let hit = reg
            .resolve_call(
                &name,
                HookCallee::Named,
                None,
                Some(Path::new("/lib/index.ts")),
            )
            .expect("the barrel's target");
        assert_eq!(hit.file, PathBuf::from("/lib/useThing.ts"));
        assert!(
            reg.resolve_call(&name, HookCallee::Named, None, Some(Path::new("/other.ts")))
                .is_none(),
            "a file that neither defines nor re-exports the hook settles nothing"
        );
    }

    #[test]
    fn same_name_in_different_files_coexist() {
        let mut a = trivial_hook("useData");
        a.file = std::path::PathBuf::from("/proj/a.ts");
        let mut b = trivial_hook("useData");
        b.file = std::path::PathBuf::from("/proj/b.ts");
        let reg = HookRegistry::from_hooks(vec![a, b]);
        assert_eq!(reg.all_keys().len(), 2);
        assert_eq!(reg.all_names(), vec!["useData".to_string()]);
    }
}
