//! Component identity: one representation, interned once (#7).
//!
//! A component is a `(file, name)` pair — [`CompOrigin`] — and the analysis
//! refers to it by [`ComponentId`], a 4-byte index into the [`ComponentTable`]
//! that interned it. Exactly the device [`crate::ir::FileId`] already is for
//! paths (ADR-019), for the same reason: identity has to be comparable, cheap,
//! and independent of anything but the thing it names.
//!
//! **Why an id rather than the display name.** The analysis used to pass
//! component identity around as the string `ComponentTable::display_name`
//! mints, which is *content-dependent*: `Widget` becomes
//! `Widget@/abs/a/Widget.tsx` the moment an unrelated file defines a second
//! `Widget`. Every table keyed by it — the results map, the shared-state
//! store, a `Versioned` label, a setter's owner — therefore re-keyed itself
//! when a distant file changed, and a lookup written against one spelling
//! missed the other. The display name is now minted **only at render**, from
//! this table, and nothing compares it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::ir::expr::{CompOrigin, ElementOrigin};
use crate::ir::module::ReExportGraph;

/// A component's identity, interned in a [`ComponentTable`].
///
/// `Copy` and 4 bytes, so it sits inside a `BTreeSet` label or a store key
/// without the allocation a name costs, and two ids compare in one
/// instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(u32);

impl ComponentId {
    /// The id every component of a hand-built IR shares.
    ///
    /// Manual-IR tests analyse one component with no registry to intern it.
    /// They never compare two components, so one reserved id is enough; a
    /// table that does not know it answers `None`, and the renderer falls back
    /// to the name the IR carries.
    pub const SYNTHETIC: ComponentId = ComponentId(u32::MAX);

    /// The owner of the store's cells (`engine::store::cell_slots`, ADR-046,
    /// ADR-051): the library stores and the URL, which no component of the
    /// program owns. A table never interns it, so it names no component, and a row
    /// it owns is a foreign write wherever it sits.
    pub const STORE: ComponentId = ComponentId(u32::MAX - 1);

    /// The owner of the module scope (#335): the top-level bindings of the
    /// program's modules, which no component owns either. Its site range
    /// holds one anchor per binding ([`crate::engine::module_scope`]), where
    /// the call relation keeps what every write of it stores.
    pub const MODULE: ComponentId = ComponentId(u32::MAX - 2);

    /// The owner of the methods of the module objects program functions
    /// made (#422, [`crate::ir::MadeObject`]), which no component's function
    /// lexically holds and no table interns: such a method is a closure of no
    /// component, which runs from its captures alone wherever it is called.
    /// It numbers no sites: each analysis grafts the object into its own
    /// range.
    pub const MODULE_OBJECTS: ComponentId = ComponentId(u32::MAX - 3);

    /// The owner of the functions of the program a component names (#485),
    /// put in its heap as closures of no component, from their captures
    /// alone, as [`Self::MODULE_OBJECTS`]'s methods are. It numbers no sites
    /// either.
    pub const MODULE_FUNCTIONS: ComponentId = ComponentId(u32::MAX - 4);

    /// A raw id, for a unit-test fixture that needs several distinct
    /// components without building a table. Production ids come only from
    /// [`ComponentTable::intern`], which is what keeps an id and the table
    /// that resolves it from disagreeing.
    #[cfg(test)]
    pub(crate) const fn from_index(i: u32) -> ComponentId {
        ComponentId(i)
    }

    /// The raw index, for a renderer that needs a stable ordering key.
    pub fn index(self) -> u32 {
        self.0
    }

    /// The first allocation-site id of this component's range: ids are
    /// numbered per file and per splice from zero, yet a child's heap holds
    /// its parents' sites and runs their closures, so each component's sites
    /// live in a range of their own, `(index + 1)·2³²` up (#247). Below the
    /// first range sit [`ExprId::fresh`](crate::ir::types::ExprId::fresh)
    /// ids, and [`Self::SYNTHETIC`]'s, which analyses alone.
    pub fn site_base(self) -> u64 {
        if self == Self::SYNTHETIC {
            return 0;
        }
        (u64::from(self.0) + 1) << 32
    }

    /// The component whose range holds site `id`; `None` below the first
    /// range: a fresh id (a child's props object) is in no component's range,
    /// and its child is the program analysis's to say
    /// ([`InterCtx::site_owner`](crate::domains::InterCtx::site_owner)).
    pub fn site_owner(id: super::types::ExprId) -> Option<ComponentId> {
        let range = id.0 >> 32;
        (range > 0)
            .then(|| u32::try_from(range - 1).ok().map(ComponentId))
            .flatten()
    }

    /// The site of the object the hook at `label` hands back: the container
    /// `useRef` returns, one per hook instance, the same on every render, as
    /// React keeps it (#268); the function a `useCallback` literal returns
    /// (#320). Hook sites count down from the top of the component's range,
    /// which lowered sites, numbered up from its base, do not reach.
    pub fn hook_site(self, label: super::types::HookLabel) -> super::types::ExprId {
        let top = self.site_base() + u64::from(u32::MAX);
        super::types::ExprId(top - label as u64)
    }
}

/// Interning table `ComponentId ↔ (file, name)`, built once from the component
/// registry and carried on the analysis result.
///
/// It also owns [`Self::display_name`], because minting that string needs the
/// collision counts and nothing else does. Keeping the two together is what
/// stops a second, disagreeing spelling from being invented elsewhere.
#[derive(Debug, Default, Clone)]
pub struct ComponentTable {
    /// A map, not a vector indexed by id: a result analysed before any table
    /// existed carries [`ComponentId::SYNTHETIC`], and registering *that* id
    /// is how such a result joins a program without its interior labels
    /// having to be rewritten.
    origins: HashMap<ComponentId, CompOrigin>,
    by_origin: HashMap<CompOrigin, ComponentId>,
    next: u32,
    /// How many files define each bare name — the only input to
    /// [`Self::display_name`], precomputed because that answer is asked once
    /// per rendered finding.
    name_counts: HashMap<String, usize>,
    /// The program's re-exports: how an import of a barrel reaches the file
    /// that defines the component ([`Self::element`]).
    re_exports: Arc<ReExportGraph>,
    /// What [`Self::element`] found behind each barrel origin: the walk runs
    /// once per origin, not at every evaluation of an element (a design
    /// system's `export *` tree is hundreds of files). Reset by anything that
    /// changes the answer.
    behind_barrels: Arc<Mutex<HashMap<CompOrigin, ElementTarget>>>,
    /// The module `const`s of the program that alias a package's member
    /// ([`crate::ir::ModuleFacts::package_aliases`], #404): an import of one,
    /// through any barrel, is that package's element.
    package_aliases: Arc<std::collections::HashSet<CompOrigin>>,
}

/// Which component of the program a JSX element instantiates
/// ([`ComponentTable::element`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementTarget {
    /// The element names this component.
    Component(ComponentId),
    /// The file neither declares nor imports the name, and several
    /// components bear it: nothing says which is meant (#7).
    Ambiguous,
    /// The name is imported from code the analysis does not see (a package):
    /// no component of the program, whatever the program names so (#389).
    Unseen,
    /// The file's declaration or import leads to no component the table
    /// holds (a value the lowering made no component, a barrel's re-export
    /// it cannot follow), or no file defines the name.
    Unresolved,
    /// A scope of the file binds the name (#392): a value, whose types the
    /// engine resolves through the binding's leaves
    /// ([`ElementOrigin::named`]) — never a component by the name.
    Value,
}

impl ComponentTable {
    /// Intern `origin`, returning the existing id when already present.
    pub fn intern(&mut self, origin: CompOrigin) -> ComponentId {
        if let Some(id) = self.by_origin.get(&origin) {
            return *id;
        }
        let id = ComponentId(self.next);
        self.next += 1;
        self.register(id, origin);
        id
    }

    /// Record `origin` under an id that already exists.
    ///
    /// For the one case that cannot go through [`Self::intern`]: a result
    /// analysed on its own carries [`ComponentId::SYNTHETIC`] in its state
    /// labels and its setter owners, so the table has to accept that id rather
    /// than mint a new one the labels would not match.
    pub fn register(&mut self, id: ComponentId, origin: CompOrigin) {
        if self.origins.contains_key(&id) {
            return;
        }
        *self.name_counts.entry(origin.name.clone()).or_default() += 1;
        self.by_origin.insert(origin.clone(), id);
        self.origins.insert(id, origin);
        self.behind_barrels = Arc::default();
    }

    /// The `(file, name)` pair `id` names. `None` for an id this table never
    /// saw — one minted by another table, or a synthetic one nothing
    /// registered.
    pub fn origin(&self, id: ComponentId) -> Option<&CompOrigin> {
        self.origins.get(&id)
    }

    /// The id `origin` was interned under, if it was.
    pub fn id_of(&self, origin: &CompOrigin) -> Option<ComponentId> {
        self.by_origin.get(origin).copied()
    }

    /// The name the component is written under in its own file, without the
    /// collision suffix. What a message means when it says "this component".
    pub fn name(&self, id: ComponentId) -> Option<&str> {
        self.origin(id).map(|o| o.name.as_str())
    }

    /// Every id this table holds, in ascending order — which for interned ids
    /// is interning order, and interning follows the registry's sorted keys,
    /// so every walk over the table is reproducible across runs.
    pub fn ids(&self) -> impl Iterator<Item = ComponentId> + '_ {
        let mut ids: Vec<ComponentId> = self.origins.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
    }

    pub fn len(&self) -> usize {
        self.origins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.origins.is_empty()
    }

    /// The name to *show* for `id`: the bare name when only one file defines
    /// it, `name@<file>` when several do.
    ///
    /// A rendering concern and nothing else. It is content-dependent by
    /// design — the suffix exists precisely to tell two same-named components
    /// apart in a report — which is exactly why no table may be keyed by it.
    /// `--entry` accepts the qualified form, and
    /// [`Self::resolve_display_name`] is its inverse.
    pub fn display_name(&self, id: ComponentId) -> Option<String> {
        let origin = self.origin(id)?;
        let count = self.name_counts.get(&origin.name).copied().unwrap_or(0);
        Some(if count <= 1 {
            origin.name.clone()
        } else {
            format!("{}@{}", origin.name, origin.file.display())
        })
    }

    /// Inverse of [`Self::display_name`]: parses `"Page"` or
    /// `"Page@/path/p.tsx"` back to the id it names, `None` when this table
    /// holds no such component.
    ///
    /// A bare name that several files define is ambiguous and answers `None`;
    /// the caller ( `--entry`) enumerates with [`Self::ids_named`] instead.
    pub fn resolve_display_name(&self, display: &str) -> Option<ComponentId> {
        match display.split_once('@') {
            Some((name, path)) => self.id_of(&CompOrigin {
                file: std::path::Path::new(path).to_path_buf(),
                name: name.to_string(),
            }),
            None => {
                let mut hits = self.ids_named(display);
                let first = hits.next()?;
                hits.next().is_none().then_some(first)
            }
        }
    }

    /// Every component written `name`, in any file, in interning order.
    pub fn ids_named<'s>(&'s self, name: &'s str) -> impl Iterator<Item = ComponentId> + 's {
        self.ids().filter(move |id| self.name(*id) == Some(name))
    }

    /// Follow imports of a barrel through `re_exports` ([`Self::element`]).
    pub fn set_re_exports(&mut self, re_exports: ReExportGraph) {
        self.re_exports = Arc::new(re_exports);
        self.behind_barrels = Arc::default();
    }

    /// The module `const`s that alias a package's member (#404), which an
    /// element imported from one, through any barrel, instantiates
    /// ([`Self::element`]).
    pub fn set_package_aliases(&mut self, aliases: std::collections::HashSet<CompOrigin>) {
        self.package_aliases = Arc::new(aliases);
        self.behind_barrels = Arc::default();
    }

    /// Which component the element `<name/>` instantiates, given what its own
    /// file proved about the name (`origin`, stamped at lowering). The one
    /// rule the inliner and every reader of the component tree apply; the
    /// import is the only route (#389):
    ///
    /// - a program definition: the component its file defines under that
    ///   name, else the one its re-exports lead to (a barrel) — never a
    ///   same-named component elsewhere, which would run another body in the
    ///   real one's place;
    /// - imported from unseen code: [`ElementTarget::Unseen`], whatever the
    ///   program defines under that name, and so is a program `const` that
    ///   aliases a package's member, imported directly or through barrels
    ///   (#404);
    /// - bound by a scope of the file: [`ElementTarget::Value`], whatever
    ///   the file imports or the program defines under that name (#392);
    /// - bound nowhere in the file, a global: the one component of that
    ///   name, the name-only fallback ADR-013 accepts — never the first of
    ///   several (#7).
    pub fn element(&self, name: &str, origin: Option<&ElementOrigin>) -> ElementTarget {
        match origin {
            Some(ElementOrigin::Unseen) => ElementTarget::Unseen,
            Some(ElementOrigin::Local(_)) => ElementTarget::Value,
            Some(ElementOrigin::Program(o)) => {
                // The file defines it: the common case, without the walk's
                // bookkeeping.
                if let Some(id) = self.id_of(o) {
                    return ElementTarget::Component(id);
                }
                let mut behind = self
                    .behind_barrels
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                *behind.entry(o.clone()).or_insert_with(|| {
                    let at = |file: &Path, name: &str| CompOrigin {
                        file: file.to_path_buf(),
                        name: name.to_string(),
                    };
                    let defines = |file: &Path, name: &str| {
                        let o = at(file, name);
                        self.by_origin.contains_key(&o) || self.package_aliases.contains(&o)
                    };
                    match self.re_exports.origin(&o.file, &o.name, &defines) {
                        Some((file, name)) if self.package_aliases.contains(&at(&file, &name)) => {
                            ElementTarget::Unseen
                        }
                        Some((file, name)) => self
                            .id_of(&CompOrigin { file, name })
                            .map_or(ElementTarget::Unresolved, ElementTarget::Component),
                        None => ElementTarget::Unresolved,
                    }
                })
            }
            None => {
                let mut named = self.ids_named(name);
                match (named.next(), named.next()) {
                    (Some(id), None) => ElementTarget::Component(id),
                    (Some(_), Some(_)) => ElementTarget::Ambiguous,
                    (None, _) => ElementTarget::Unresolved,
                }
            }
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn origin(file: &str, name: &str) -> CompOrigin {
        CompOrigin {
            file: PathBuf::from(file),
            name: name.to_string(),
        }
    }

    #[test]
    fn interning_is_idempotent_and_two_files_are_two_ids() {
        let mut t = ComponentTable::default();
        let a = t.intern(origin("/a/W.tsx", "W"));
        let b = t.intern(origin("/b/W.tsx", "W"));
        assert_ne!(a, b);
        assert_eq!(t.intern(origin("/a/W.tsx", "W")), a, "same origin, same id");
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn the_display_suffix_appears_only_on_a_collision() {
        let mut t = ComponentTable::default();
        let solo = t.intern(origin("/a/Solo.tsx", "Solo"));
        assert_eq!(t.display_name(solo).as_deref(), Some("Solo"));
        let a = t.intern(origin("/a/W.tsx", "W"));
        let b = t.intern(origin("/b/W.tsx", "W"));
        assert_eq!(t.display_name(a).as_deref(), Some("W@/a/W.tsx"));
        assert_eq!(t.display_name(b).as_deref(), Some("W@/b/W.tsx"));
        assert_eq!(
            t.display_name(solo).as_deref(),
            Some("Solo"),
            "an unrelated collision leaves a unique name alone"
        );
    }

    /// The property that made the display name unusable as a key: interning an
    /// unrelated component *changes* an existing one's rendered name. Harmless
    /// now that nothing but the renderer reads it, and asserted so the day
    /// someone keys a table by it again, this test says why not.
    #[test]
    fn interning_a_namesake_changes_an_existing_display_name_but_not_its_id() {
        let mut t = ComponentTable::default();
        let a = t.intern(origin("/a/W.tsx", "W"));
        assert_eq!(t.display_name(a).as_deref(), Some("W"));
        t.intern(origin("/b/W.tsx", "W"));
        assert_eq!(t.display_name(a).as_deref(), Some("W@/a/W.tsx"));
        assert_eq!(t.id_of(&origin("/a/W.tsx", "W")), Some(a), "id is stable");
    }

    #[test]
    fn resolve_display_name_round_trips_both_forms() {
        let mut t = ComponentTable::default();
        let solo = t.intern(origin("/a/Solo.tsx", "Solo"));
        let a = t.intern(origin("/a/W.tsx", "W"));
        let b = t.intern(origin("/b/W.tsx", "W"));
        assert_eq!(t.resolve_display_name("Solo"), Some(solo));
        assert_eq!(t.resolve_display_name("W@/a/W.tsx"), Some(a));
        assert_eq!(t.resolve_display_name("W@/b/W.tsx"), Some(b));
        assert_eq!(t.resolve_display_name("W"), None, "ambiguous bare name");
        assert_eq!(t.resolve_display_name("Nope"), None);
    }

    #[test]
    fn a_synthetic_id_belongs_to_no_table_until_registered() {
        let mut t = ComponentTable::default();
        t.intern(origin("/a/W.tsx", "W"));
        assert_eq!(t.origin(ComponentId::SYNTHETIC), None);
        assert_eq!(t.display_name(ComponentId::SYNTHETIC), None);

        // A standalone analysis stamped SYNTHETIC into its own labels; the
        // table takes that id rather than minting one they would not match.
        t.register(ComponentId::SYNTHETIC, origin("/solo.tsx", "Solo"));
        assert_eq!(
            t.display_name(ComponentId::SYNTHETIC).as_deref(),
            Some("Solo")
        );
        assert!(t.ids().any(|i| i == ComponentId::SYNTHETIC));
    }

    #[test]
    fn interning_after_a_registered_id_does_not_collide_with_it() {
        let mut t = ComponentTable::default();
        t.register(ComponentId::SYNTHETIC, origin("/solo.tsx", "Solo"));
        let a = t.intern(origin("/a/W.tsx", "W"));
        assert_ne!(a, ComponentId::SYNTHETIC);
        assert_eq!(t.len(), 2);
    }
}
