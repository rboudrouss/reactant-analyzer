//! Per-file module facts: the directive prologue and the resolved import
//! edges (ADR-026 §1).
//!
//! Two things the rest of the pipeline could not see before: what a file
//! *declares about itself* (`"use client"`, `"use server"` — React Server
//! Component directives, not a bundler convention) and *which analyzed files
//! it pulls in*. Both are file-level, so neither fits `ComponentIR`: a
//! directive governs every symbol in the module at once, and an import edge
//! has no component to hang off.
//!
//! The table is deliberately uninterpreted. It records the directive strings
//! verbatim and the edges as resolved paths; assigning meaning to
//! `"use client"` is the caller's job ([`ModuleTable::reachable_from`] is
//! the one shared mechanism, because "the directive marks a boundary and
//! everything imported below it inherits it" is how *every* RSC directive
//! works, not something specific to one of them).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::assumptions::{Assumption, Assumptions};

/// What one lowered file declares about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleFacts {
    /// Directive prologue strings, in source order, unquoted: `"use client"`,
    /// `"use strict"`, … Only the prologue — a string expression statement
    /// after the first non-directive statement is not a directive.
    pub directives: Vec<String>,
    /// Files this module imports, deduped, in first-seen order. Only edges
    /// the `ImportResolver` mapped to a real file: npm packages and
    /// unresolvable aliases leave no edge.
    ///
    /// Covers `import`, side-effect `import "./x"`, and the re-export forms
    /// (`export … from`, `export * from`), because a barrel re-export carries
    /// a directive boundary exactly like a plain import does.
    pub imports: Vec<PathBuf>,
    /// The `imports` that stand in for a package's compiled entry
    /// ([`crate::resolver::ImportResolver::is_compiled_entry`]): the module's
    /// code, not its directives.
    pub compiled_entries: Vec<PathBuf>,
    /// The names this module exports *from another analyzed file* — what a
    /// barrel is made of (#49, #226).
    pub re_exports: ReExports,
    /// The definitions this module reads as a value, anywhere but as a JSX
    /// element's tag or in an `export` clause (#313): what an element whose
    /// type the analysis cannot place (`<Comp/>` with `Comp = c ? A : B`), a
    /// library or a lazy import may mount.
    pub value_refs: Vec<ValueRef>,
    /// Every read of a definition in this module, once per occurrence, an
    /// export clause and a type aside: a call naming it, an element's tag,
    /// an alias, a member, an argument (#296).
    pub reads: Vec<ValueRef>,
    /// The member names an accessor this module writes defines (#334).
    pub accessors: AccessorNames,
    /// Every name the module binds at its top level, whatever the form (a
    /// `let`, a `const`, a function, a class): its module scope (#335).
    pub bindings: Vec<String>,
    /// The names the module imports from another analysed file: `(local
    /// name, origin file, the name the origin exports it under)` (#335).
    pub imported: Vec<(String, PathBuf, String)>,
    /// The local names of the values the module imports from a specifier
    /// the resolver maps to no file — a package's code, as #389 reads a JSX
    /// name imported so ([`crate::engine::Handover`]).
    pub packages: Vec<String>,
    /// The same imports with where they come from: `(local name, specifier,
    /// the name the package exports it under)`, `default` for a default
    /// import and `*` for a namespace (#499).
    pub package_imports: Vec<(String, String, String)>,
    /// What the module re-exports straight from a package: `(specifier, the
    /// name the package exports it under)`, `*` for `export *` (#296).
    pub package_re_exports: Vec<(String, String)>,
    /// The first write of the module whose receiver is rooted at one of its
    /// package imports and that may install code there (`None`: none): a
    /// write that may make program code part of a package's export
    /// ([`crate::engine::Handover`], #403).
    pub member_install: Option<MemberInstall>,
    /// The first write rooted at each name the module imports from another
    /// analysed file (`(local name, write)`): a write into a package import
    /// where that name denotes a module `const` aliasing a package's member
    /// (#404, [`crate::engine::ModuleScope`]).
    pub import_installs: Vec<(String, MemberInstall)>,
    /// The module `const`s that alias a member of a package import (#404): a
    /// `const` whose initializer is nothing but a chain of static members
    /// rooted at one, or at another such alias. The package's element or
    /// callee, as the chain written in place is.
    pub package_aliases: Vec<String>,
    /// The tracked globals (`Array`, `Object`, #391, #428) the module binds
    /// anywhere or writes into: there the name may not be the language's.
    pub globals_shadowed: Vec<String>,
    /// The uses of the file's own top-level names and of its program
    /// imports that may let the program change a module object
    /// ([`ModuleTable::const_uses`], #422).
    pub const_uses: Vec<ConstUse>,
    /// `import * as ns from "./x"`: the local, and the file.
    pub namespace_imports: Vec<(String, PathBuf)>,
    /// Files whose namespace object the file hands on as a value: an
    /// `import("./x")`, an `export * as ns from "./x"`.
    pub opened_modules: Vec<PathBuf>,
    /// The module `const`s the file initialises with a call of one of its
    /// own top-level names (`const channel = createChannel()`): the
    /// `const`, and the name called (#422).
    pub made_consts: Vec<(String, String)>,
}

/// A [`ConstUse`] resolved to the binding it names ([`ModuleTable::const_uses`]).
#[derive(Debug, Clone)]
pub struct ResolvedUse<'u> {
    /// The file and the name that declare the binding.
    pub key: (PathBuf, String),
    /// The member path off the binding.
    pub path: &'u [String],
    /// The use.
    pub of: &'u ConstUse,
}

/// How a use of a name may change a module object (#419, #422).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstUseKind {
    /// The name (a member chain off it) is written to.
    Write,
    /// The chain is read as a value: what it holds escapes there.
    Value,
    /// The chain is the receiver of a call through one of its members.
    Receiver,
    /// The name is the first argument of React's `useContext` (#28): the
    /// context React reads, handed to nothing else.
    ContextRead,
    /// The chain is the type of a JSX element (`<X>`, `<X.Provider>`):
    /// React reads it, and mounts the element (#28).
    Element,
}

/// One use of a name that may stand for a module object (#419, #422): the
/// static member path off it that is used, and for a call's receiver the
/// member called (`None`: a key no literal names, or a tag or a `new`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstUse {
    pub root: String,
    pub path: Vec<String>,
    pub kind: ConstUseKind,
    pub member: Option<String>,
    /// Where a [`ConstUseKind::ContextRead`] call or a
    /// [`ConstUseKind::Element`] opening tag starts, as the lowering places
    /// the hook call and the element it makes of it.
    pub at: Option<crate::ir::SourceRange>,
}

/// A write into a package import, as [`ModuleFacts::member_install`] names
/// it: its line and its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemberInstall {
    pub line: usize,
    pub text: String,
}

/// The member names some accessor of the program defines (#334): an object
/// literal's or a class's `get` / `set` (static too), or a descriptor
/// `Object.defineProperty` and its kin may install one with. A read (a
/// write) of such a name runs code wherever the object holding the accessor
/// is the receiver, so on an object the heap does not place it is a call the
/// analysis cannot see. A name no constant spells (a computed accessor key, a
/// descriptor keyed by a variable) may be any name.
///
/// A plain object the library builds — React's props object, the object
/// `useRef` returns — has `Object.prototype` as its prototype and only own
/// data members (React 19.3.1: `jsxProd` keeps the compiler's literal or
/// copies it into `{}`, `react-jsx-runtime.production.js:18-22`;
/// `createElement` copies into `{}`, `react.production.js:455-463`; `useRef`
/// returns `{ current }`, `react-dom-client.production.js:5855`). Neither a
/// literal's or a class's accessor nor a `Proxy` can be on that chain, since
/// `Object.prototype`'s own prototype is `null` and cannot change: a read
/// off one runs only an accessor a descriptor installed, on it or on
/// `Object.prototype`, or one of a prototype the program set on it
/// ([`AccessorNames::may_run_off_plain`], #336).
///
/// The same holds of an object literal of the program, whose prototype is
/// `Object.prototype` too: a member it does not hold as its own is one
/// `Object.prototype` holds ([`OBJECT_PROTOTYPE_MEMBERS`]), one the program
/// supplies to an object that exists — as an accessor or as data — or any
/// once the program sets a prototype that may be any object; anything else
/// reads `undefined` ([`AccessorNames::literal_may_inherit`], #340).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessorNames {
    /// Every name an accessor of the program may have.
    all: NameSet,
    /// The names a descriptor installs on an object that exists
    /// (`Object.defineProperty` and its kin, `__defineGetter__`), and the
    /// accessors of a literal the program makes another object's prototype.
    installed: NameSet,
    /// The names the program may give an object that exists, an accessor or
    /// data alike: every name `installed` holds, a data descriptor's, a data
    /// member of a literal it makes a prototype, and a member it writes on
    /// what may be `Object.prototype` — any name once such a value flows
    /// anywhere but into a member access, a comparison or `Object.create`.
    supplied: NameSet,
    /// Built from the program's files: an `AccessorNames` no scan built
    /// knows nothing of what they supply.
    scanned: bool,
    /// The program makes something other than a literal an object's
    /// prototype (`Object.setPrototypeOf(o, p)`, `o.__proto__ = p`): any
    /// object of the program, a `Proxy` included, may then be on any chain.
    reprototyped: bool,
    /// The run declares that plain objects run no accessor of the program
    /// ([`Assumption::PlainObjectsRunNoAccessor`], ADR-048). A premise of the
    /// run, not a fact of the files: set by [`AccessorNames::under`], never
    /// by lowering.
    plain_runs_none: bool,
}

/// Member names, as far as which keys they may spell goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct NameSet {
    names: std::collections::BTreeSet<String>,
    /// Some name of `names` may be a number's key ([`AccessKey::Number`]).
    numeric: bool,
    any: bool,
}

/// The members `Object.prototype` holds (ECMA-262 §20.1.3 and Annex B.2.2):
/// what a read off an object whose prototype it is finds there when the
/// object does not hold the member as its own.
pub const OBJECT_PROTOTYPE_MEMBERS: &[&str] = &[
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// What a member read or write selects, as far as the accessors of the
/// program it may run go (#336).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKey<'a> {
    /// The member a constant spells.
    Named(&'a str),
    /// A key known to be a number no constant spells (`xs[i]`, `i` an
    /// interval): `ToPropertyKey` makes it the number's canonical string
    /// (`"1"`, `"-0.5"`, `"NaN"`), so only a name that spells a number, or a
    /// definition of any name, may be an accessor of it.
    Number,
    /// A key nothing is known of.
    Any,
    /// The `length` of an array or a string: an own data property the
    /// language makes non-configurable, so no accessor defines it and a read
    /// consults no prototype nor `Proxy` trap (`defineProperty` throws on it).
    Own,
}

impl<'a> AccessKey<'a> {
    /// A key a constant may spell (`None`: nothing is known of it).
    pub fn of(member: Option<&'a str>) -> Self {
        member.map_or(AccessKey::Any, AccessKey::Named)
    }

    /// `name` off a receiver known, or not, to be an array or a string.
    pub fn member(name: &'a str, array_or_string: bool) -> Self {
        match array_or_string && name == "length" {
            true => AccessKey::Own,
            false => AccessKey::Named(name),
        }
    }
}

/// May `name` be the key of a number? A superset of the canonical numeric
/// strings `ToString(number)` gives: every one of them parses as a float.
pub(crate) fn spells_number(name: &str) -> bool {
    name.parse::<f64>().is_ok()
}

impl NameSet {
    fn add(&mut self, member: Option<&str>) {
        match member {
            Some(m) => {
                self.numeric |= spells_number(m);
                self.names.insert(m.to_string());
            }
            None => self.any = true,
        }
    }

    fn extend(&mut self, other: &NameSet) {
        self.names.extend(other.names.iter().cloned());
        self.numeric |= other.numeric;
        self.any |= other.any;
    }

    fn may_name(&self, key: AccessKey<'_>) -> bool {
        match key {
            AccessKey::Own => false,
            _ if self.any => true,
            AccessKey::Named(m) => self.names.contains(m),
            AccessKey::Number => self.numeric,
            AccessKey::Any => !self.names.is_empty(),
        }
    }
}

impl AccessorNames {
    /// Whether this fact says anything (profiling).
    pub fn contributes(&self) -> bool {
        self.reprototyped
            || [&self.all, &self.installed, &self.supplied]
                .iter()
                .any(|s| s.any || !s.names.is_empty())
    }

    /// One line for the profile: each set's names (or `*`), and the flags.
    pub fn summary(&self) -> String {
        let set = |s: &NameSet| match s.any {
            true => "*".to_string(),
            false => format!(
                "{:?}",
                s.names
                    .iter()
                    .take(12)
                    .map(String::as_str)
                    .collect::<Vec<_>>()
            ),
        };
        format!(
            "all={} installed={} supplied={} reprototyped={}",
            set(&self.all),
            set(&self.installed),
            set(&self.supplied),
            self.reprototyped
        )
    }

    /// The names of a program whose files are yet to be scanned: what they
    /// supply is then known ([`AccessorNames::literal_may_inherit`]).
    pub fn scanned() -> Self {
        AccessorNames {
            scanned: true,
            ..AccessorNames::default()
        }
    }

    /// An accessor of `member` (`None`: a name no constant spells).
    pub fn define(&mut self, member: Option<&str>) {
        self.all.add(member);
    }

    /// An accessor of `member` installed on an object that may exist before
    /// it, `Object.prototype` included: by a descriptor, or as a member of a
    /// literal made a prototype.
    pub fn install(&mut self, member: Option<&str>) {
        self.all.add(member);
        self.installed.add(member);
        self.supplied.add(member);
    }

    /// A data member `member` given to an object that may exist before it,
    /// `Object.prototype` included.
    pub fn supply(&mut self, member: Option<&str>) {
        self.supplied.add(member);
    }

    /// The program makes something other than a literal an object's
    /// prototype.
    pub fn reprototype(&mut self) {
        self.reprototyped = true;
    }

    /// The program reaches the reflective API where no scan follows it (an
    /// alias of `Object`, `Object.defineProperty` passed on, #366): it may
    /// install or supply any name, and set any prototype.
    pub fn know_nothing(&mut self) {
        self.install(None);
        self.reprototype();
    }

    /// The names either defines.
    pub fn extend(&mut self, other: &AccessorNames) {
        self.all.extend(&other.all);
        self.installed.extend(&other.installed);
        self.supplied.extend(&other.supplied);
        self.scanned |= other.scanned;
        self.reprototyped |= other.reprototyped;
        self.plain_runs_none |= other.plain_runs_none;
    }

    /// May a read or a write of `key` run an accessor of the program?
    pub fn may_run(&self, key: AccessKey<'_>) -> bool {
        self.all.may_name(key)
    }

    /// These names under the assumptions the run declares (ADR-048).
    pub fn under(mut self, assumptions: &Assumptions) -> Self {
        self.plain_runs_none |= assumptions.holds(Assumption::PlainObjectsRunNoAccessor);
        self
    }

    /// May a read or a write of `key` off a plain object the library builds
    /// run an accessor of the program? Only one a descriptor installed, or
    /// any when the program sets a prototype it may hand such an object to,
    /// unless the run declares that none does (the one place
    /// [`Assumption::PlainObjectsRunNoAccessor`] is read).
    pub fn may_run_off_plain(&self, key: AccessKey<'_>) -> bool {
        !self.plain_runs_none && self.may_run_off_array(key)
    }

    /// May a read or a write of `key` off an array — a literal's, or the new
    /// one a builtin returns — run an accessor of the program (#530)? Its
    /// chain is `Array.prototype`'s, and no literal defines an accessor on
    /// it: only one a descriptor installed, or any when the program sets a
    /// prototype it may hand an array to.
    pub fn may_run_off_array(&self, key: AccessKey<'_>) -> bool {
        self.installed.may_name(key) || (self.reprototyped && self.may_run(key))
    }

    /// May an object literal of the program that holds no member `key` as
    /// its own, nor a `__proto__`, read something there (#340)? Its
    /// prototype is `Object.prototype`, whose own prototype is `null`: only a
    /// member that one holds, or one the program supplies to an object that
    /// exists, or any when the program sets a prototype that may be any
    /// object, or when these names know nothing of the program. A key no
    /// constant names may be any of those. No assumption is read: a literal
    /// is not an object the library builds.
    pub fn literal_may_inherit(&self, key: AccessKey<'_>) -> bool {
        let AccessKey::Named(member) = key else {
            return true;
        };
        !self.scanned
            || self.reprototyped
            || OBJECT_PROTOTYPE_MEMBERS.contains(&member)
            || self.supplied.may_name(key)
    }

    /// No accessor of the program may run at any read.
    pub fn is_empty(&self) -> bool {
        !self.all.any && self.all.names.is_empty()
    }

    /// The names spelled, sorted, and whether any name may be one.
    pub fn names(&self) -> (impl Iterator<Item = &str>, bool) {
        (self.all.names.iter().map(String::as_str), self.all.any)
    }
}

/// A definition a module reads as a value ([`ModuleFacts::value_refs`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ValueRef {
    /// The definition `name` of `file`, as the module's own top-level name or
    /// a named import resolves it.
    Named(PathBuf, String),
    /// Any definition of `file`: a default or namespace import, a dynamic
    /// `import()`.
    File(PathBuf),
}

impl ModuleFacts {
    pub fn has_directive(&self, directive: &str) -> bool {
        self.directives.iter().any(|d| d == directive)
    }
}

/// One module's re-exports, restricted to specifiers the `ImportResolver`
/// mapped to a real file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReExports {
    /// `(exported, origin file, origin name)`: `export { a as b } from "./x"`,
    /// an imported binding exported again (`import { a } from "./x"; export
    /// { a as b }`), a local binding exported under another name (`export { a
    /// as b }`), and a binding of one of React's wrappers around a name
    /// (`const b = memo(a)`, `export default memo(a)`, #64). A default import
    /// forwarded is the origin's `default` (#495).
    pub named: Vec<(String, PathBuf, String)>,
    /// `export * from "./x"` targets, in source order.
    pub star: Vec<PathBuf>,
    /// The module's own top-level names, recorded only when `star` is
    /// non-empty or a `default` is forwarded: a local export shadows a star
    /// re-export and is not the default, and a declared name stands in for
    /// "maybe exported locally" — stopping there is sound.
    pub declared: HashSet<String>,
    /// The binding the module's own `export default` is, when no `named` edge
    /// forwards it: what a question for `default` reaches (#494), and only
    /// that question.
    pub own_default: Option<(PathBuf, String)>,
}

impl ReExports {
    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.star.is_empty() && self.own_default.is_none()
    }
}

/// `file → ReExports` for every lowered file that re-exports anything: the
/// relation an import of a barrel is followed through.
#[derive(Debug, Clone, Default)]
pub struct ReExportGraph(HashMap<PathBuf, ReExports>);

impl ReExportGraph {
    /// The definition `name` exported by `file` stands for, following `file`'s
    /// re-exports transitively — `(file, name)` itself when `defines` holds
    /// there. Never a search outside the chain: a name the chain does not
    /// reach is `None`, and so is a name two `export *` targets both provide
    /// (ambiguous, which ES excludes from the namespace).
    pub fn origin(
        &self,
        file: &Path,
        name: &str,
        defines: &dyn Fn(&Path, &str) -> bool,
    ) -> Option<(PathBuf, String)> {
        self.walk(file, name, defines, &mut HashSet::new())
    }

    fn walk(
        &self,
        file: &Path,
        name: &str,
        defines: &dyn Fn(&Path, &str) -> bool,
        seen: &mut HashSet<(PathBuf, String)>,
    ) -> Option<(PathBuf, String)> {
        if !seen.insert((file.to_path_buf(), name.to_string())) {
            return None;
        }
        if defines(file, name) {
            return Some((file.to_path_buf(), name.to_string()));
        }
        let edges = self.0.get(file)?;
        if let Some((_, from, imported)) = edges.named.iter().find(|(e, _, _)| e == name) {
            return self.walk(from, imported, defines, seen);
        }
        if name == "default" {
            let (from, own) = edges.own_default.as_ref()?;
            return self.walk(from, own, defines, seen);
        }
        if edges.declared.contains(name) {
            return None;
        }
        // A name asked through `export *` is a named export: a star never
        // forwards a default, which a question for `default` reaches above.
        let mut found: Option<(PathBuf, String)> = None;
        for from in &edges.star {
            if let Some(hit) = self.walk(from, name, defines, seen) {
                if found.as_ref().is_some_and(|f| *f != hit) {
                    return None;
                }
                found = Some(hit);
            }
        }
        found
    }
}

/// The accessor facts a program's readers read (#334): one fact, unless the
/// run declares files outside the app's realm ([`Assumption::ForeignRealmFiles`],
/// #379). Then a read in an app file reads the join of the app files' facts,
/// and a read in a foreign file reads the whole program's: the declaration
/// says what the foreign files do not do to the app, not what the app and
/// the other foreign files do to them.
#[derive(Debug, Clone, Default)]
pub struct ProgramAccessors {
    app: std::sync::Arc<AccessorNames>,
    foreign: Option<ForeignReaders>,
}

#[derive(Debug, Clone)]
struct ForeignReaders {
    files: HashSet<PathBuf>,
    whole: std::sync::Arc<AccessorNames>,
}

impl ProgramAccessors {
    /// The join `app` of the files that read it, and `whole` of every file,
    /// for the readers in `foreign_files`.
    pub fn new(app: AccessorNames, foreign_files: HashSet<PathBuf>, whole: AccessorNames) -> Self {
        ProgramAccessors {
            app: std::sync::Arc::new(app),
            foreign: (!foreign_files.is_empty()).then(|| ForeignReaders {
                files: foreign_files,
                whole: std::sync::Arc::new(whole),
            }),
        }
    }

    /// These facts under the assumptions the run declares ([`AccessorNames::under`]).
    pub fn under(mut self, assumptions: &Assumptions) -> Self {
        self.app = std::sync::Arc::new((*self.app).clone().under(assumptions));
        if let Some(f) = &mut self.foreign {
            f.whole = std::sync::Arc::new((*f.whole).clone().under(assumptions));
        }
        self
    }

    /// What a read in `file` reads.
    pub fn read_in(&self, file: &Path) -> &std::sync::Arc<AccessorNames> {
        match &self.foreign {
            Some(f) if f.files.contains(file) => &f.whole,
            _ => &self.app,
        }
    }
}

impl From<AccessorNames> for ProgramAccessors {
    /// One fact for every reader.
    fn from(names: AccessorNames) -> Self {
        ProgramAccessors {
            app: std::sync::Arc::new(names),
            foreign: None,
        }
    }
}

/// `path → ModuleFacts` for every successfully lowered file.
///
/// Empty when the IR was built by hand (unit tests) — every query then
/// answers "unknown", which each caller must read as *no proof*, never as
/// proof of the negative.
#[derive(Debug, Clone, Default)]
pub struct ModuleTable {
    files: HashMap<PathBuf, ModuleFacts>,
}

impl ModuleTable {
    pub fn insert(&mut self, path: PathBuf, facts: ModuleFacts) {
        self.files.insert(path, facts);
    }

    pub fn facts(&self, path: &Path) -> Option<&ModuleFacts> {
        self.files.get(path)
    }

    /// Every module `const` of the program that aliases a package's member
    /// ([`ModuleFacts::package_aliases`], #404), by its file and name.
    pub fn package_aliases(&self) -> HashSet<crate::ir::expr::CompOrigin> {
        self.files
            .iter()
            .flat_map(|(file, f)| {
                f.package_aliases
                    .iter()
                    .map(move |name| crate::ir::expr::CompOrigin {
                        file: file.clone(),
                        name: name.clone(),
                    })
            })
            .collect()
    }

    /// Every use the files record ([`ModuleFacts::const_uses`]) of a name
    /// that may stand for a top-level binding of an analysed file, resolved
    /// to the file and name that declare it — through an import and any
    /// barrel, or a namespace import's member —, with the member path off
    /// it; and the files whose namespace object is handed on as a value (a
    /// namespace import read whole, an `import()`, an `export * as`), every
    /// binding of which may be changed there. A use no analysed file
    /// declares is left out.
    pub fn const_uses(&self) -> (Vec<ResolvedUse<'_>>, Vec<PathBuf>) {
        let graph = self.re_export_graph();
        let declares = |file: &Path, name: &str| {
            self.facts(file)
                .is_some_and(|f| f.bindings.iter().any(|b| b == name))
        };
        let mut out = Vec::new();
        let mut opened: Vec<PathBuf> = Vec::new();
        for (file, facts) in &self.files {
            opened.extend(facts.opened_modules.iter().cloned());
            for u in &facts.const_uses {
                let imported = facts
                    .imported
                    .iter()
                    .find(|(local, _, _)| *local == u.root)
                    .map(|(_, origin, exported)| (origin, exported));
                let namespace = facts
                    .namespace_imports
                    .iter()
                    .find(|(local, _)| *local == u.root)
                    .map(|(_, f)| f);
                let target = if let Some((origin, exported)) = imported {
                    graph
                        .origin(origin, exported, &declares)
                        .map(|key| (key, u.path.as_slice()))
                } else if let Some(ns) = namespace {
                    match u.path.split_first() {
                        None if u.kind != ConstUseKind::Receiver => {
                            opened.push(ns.clone());
                            None
                        }
                        Some((first, rest)) => {
                            graph.origin(ns, first, &declares).map(|key| (key, rest))
                        }
                        None => None,
                    }
                } else if facts.bindings.contains(&u.root) {
                    Some(((file.clone(), u.root.clone()), u.path.as_slice()))
                } else {
                    None
                };
                if let Some((key, path)) = target {
                    out.push(ResolvedUse { key, path, of: u });
                }
            }
        }
        (out, opened)
    }

    /// The module object constants (`trees`, by file and name) the program
    /// may change (#419): a write rooted at the name or at an import of it,
    /// in any file; an object of the literal — the constant itself, or a
    /// nested object — read as a value or used as a call's receiver; a
    /// namespace object of the constant's file handed on as a value (a
    /// namespace import read whole, an `import()`, an `export * as`). A
    /// primitive member read as a value, or the receiver of a call of one of
    /// its methods, is a copy: nothing of the literal escapes there. Nor does
    /// an object of the literal that is the receiver of a call of a member
    /// written as a name `callable` says is a function of the program that
    /// reads no `this` (`notifications.show(…)` for `show: showNotification`).
    pub fn const_exposures(
        &self,
        trees: &HashMap<(PathBuf, String), Arc<crate::ir::ConstTree>>,
        callable: &dyn Fn(&Path, &str) -> bool,
    ) -> HashSet<(PathBuf, String)> {
        use crate::ir::ConstTree;
        let graph = self.re_export_graph();
        let declares = |file: &Path, name: &str| {
            self.facts(file)
                .is_some_and(|f| f.bindings.iter().any(|b| b == name))
        };
        let mut out = HashSet::new();
        let (uses, opened) = self.const_uses();
        for u in uses {
            let Some(tree) = trees.get(&u.key) else {
                continue;
            };
            let escapes = match (u.of.kind, tree.at(u.path)) {
                (ConstUseKind::Write, _) => true,
                (ConstUseKind::Receiver, Some(ConstTree::Object { members, .. })) => {
                    let called =
                        u.of.member.as_deref().and_then(|m| {
                            members.iter().rev().find(|(k, _)| k == m).map(|(_, v)| v)
                        });
                    !matches!(called, Some(ConstTree::Name { file, name }) if callable(file, name))
                }
                (ConstUseKind::Value | ConstUseKind::ContextRead | ConstUseKind::Element, node) => {
                    matches!(node, Some(ConstTree::Object { .. }))
                }
                (ConstUseKind::Receiver, _) => false,
            };
            if escapes {
                out.insert(u.key);
            }
        }
        for f in opened {
            for (file, name) in trees.keys() {
                let reexported = graph
                    .origin(&f, name, &declares)
                    .is_some_and(|(of, on)| of == *file && on == *name);
                if *file == f || reexported {
                    out.insert((file.clone(), name.clone()));
                }
            }
        }
        out
    }

    /// The re-export relation of every file that has one.
    pub fn re_export_graph(&self) -> ReExportGraph {
        ReExportGraph(
            self.files
                .iter()
                .filter(|(_, f)| !f.re_exports.is_empty())
                .map(|(p, f)| (p.clone(), f.re_exports.clone()))
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.keys()
    }

    /// `true` iff `path` was lowered and declares `directive` itself.
    pub fn declares(&self, path: &Path, directive: &str) -> bool {
        self.files
            .get(path)
            .is_some_and(|f| f.has_directive(directive))
    }

    /// The member names some lowered module defines an accessor of (#334).
    ///
    /// The one place the per-file facts are joined into the program's. A
    /// file `foreign` names does not share a realm with the files that read
    /// the fact ([`Assumption::ForeignRealmFiles`], #379): what it defines,
    /// installs and supplies, and whether it re-prototypes, are all left out
    /// of what the other files read ([`ProgramAccessors::read_in`]). That it
    /// was scanned is not: the program's files were read.
    pub fn accessor_names(&self, foreign: &dyn Fn(&Path) -> bool) -> ProgramAccessors {
        let mut app = AccessorNames::default();
        let mut whole = AccessorNames::default();
        let mut foreign_files: HashSet<PathBuf> = HashSet::new();
        for (path, facts) in &self.files {
            let is_foreign = foreign(path);
            if crate::profile::on() && facts.accessors.contributes() {
                eprintln!(
                    "[profile] accessor-fact{} {} {}",
                    if is_foreign { "-foreign" } else { "" },
                    path.display(),
                    facts.accessors.summary()
                );
            }
            whole.extend(&facts.accessors);
            if is_foreign {
                foreign_files.insert(path.clone());
                app.scanned |= facts.accessors.scanned;
            } else {
                app.extend(&facts.accessors);
            }
        }
        if crate::profile::on() {
            eprintln!("[profile] accessor-fact <program> {}", app.summary());
        }
        ProgramAccessors::new(app, foreign_files, whole)
    }

    /// `true` iff any lowered module declares `directive`.
    ///
    /// The gate for every directive-derived rule: a codebase that never
    /// writes `"use client"` is not an RSC codebase, and reasoning about
    /// which of its modules are "server" would be fiction.
    pub fn any_declares(&self, directive: &str) -> bool {
        self.files.values().any(|f| f.has_directive(directive))
    }

    /// Every module reachable from `seeds` through import edges, seeds
    /// included — stopping at, and excluding, any module that declares
    /// `boundary`.
    ///
    /// The boundary argument is the RSC directive rule in one place: a
    /// directive is written once at the top of a module and governs
    /// everything imported below it, so a walk that starts in one environment
    /// ends where the next one is declared. Pass `None` for a plain forward
    /// reachability walk.
    ///
    /// A directive walk does not enter a compiled entry either: whether the
    /// build gave it the directive is not in its source, so it is left out
    /// exactly as an npm package, which leaves no edge, is.
    pub fn reachable_from<'p>(
        &self,
        seeds: impl IntoIterator<Item = &'p Path>,
        boundary: Option<&str>,
    ) -> HashSet<PathBuf> {
        let blocked = |p: &Path| {
            boundary.is_some_and(|d| self.files.get(p).is_some_and(|f| f.has_directive(d)))
        };
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut queue: VecDeque<PathBuf> = VecDeque::new();
        for s in seeds {
            if !blocked(s) && seen.insert(s.to_path_buf()) {
                queue.push_back(s.to_path_buf());
            }
        }
        while let Some(path) = queue.pop_front() {
            let Some(facts) = self.files.get(&path) else {
                continue;
            };
            for dep in &facts.imports {
                let compiled = boundary.is_some() && facts.compiled_entries.contains(dep);
                if !compiled && !blocked(dep) && seen.insert(dep.clone()) {
                    queue.push_back(dep.clone());
                }
            }
        }
        seen
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(directives: &[&str], imports: &[&str]) -> ModuleFacts {
        ModuleFacts {
            directives: directives.iter().map(|s| s.to_string()).collect(),
            imports: imports.iter().map(PathBuf::from).collect(),
            ..Default::default()
        }
    }

    fn graph(entries: &[(&str, ReExports)]) -> ReExportGraph {
        ReExportGraph(
            entries
                .iter()
                .map(|(p, r)| (PathBuf::from(p), r.clone()))
                .collect(),
        )
    }

    fn named(exported: &str, from: &str, imported: &str) -> (String, PathBuf, String) {
        (exported.into(), PathBuf::from(from), imported.into())
    }

    fn star(from: &[&str]) -> ReExports {
        ReExports {
            star: from.iter().map(PathBuf::from).collect(),
            ..Default::default()
        }
    }

    fn defining(names: &[&str], any: bool) -> AccessorNames {
        let mut out = AccessorNames::default();
        for n in names {
            out.define(Some(n));
        }
        if any {
            out.define(None);
        }
        out
    }

    /// The declared premise silences exactly the plain-object reads: both
    /// halves (an installed accessor, a re-prototyped program) at once, and
    /// no other read.
    #[test]
    fn the_assumption_silences_only_the_plain_object_reads() {
        let mut installed = defining(&["p"], false);
        installed.install(Some("p"));
        let mut reprototyped = defining(&["q"], false);
        reprototyped.reprototype();
        let mut declared = Assumptions::default();
        declared.declare(Assumption::PlainObjectsRunNoAccessor);
        for (names, key) in [(installed, "p"), (reprototyped, "q")] {
            assert!(names.may_run_off_plain(AccessKey::Named(key)));
            let under = names.under(&declared);
            assert!(!under.may_run_off_plain(AccessKey::Named(key)));
            assert!(!under.may_run_off_plain(AccessKey::Any));
            assert!(under.may_run(AccessKey::Named(key)));
        }
        // Not declared: unchanged.
        let mut installed = defining(&["p"], false);
        installed.install(Some("p"));
        assert!(
            installed
                .under(&Assumptions::default())
                .may_run_off_plain(AccessKey::Named("p"))
        );
    }

    /// The join leaves a foreign file's four sets out of what the app files
    /// read, and gives its own readers the whole program's.
    #[test]
    fn a_foreign_file_feeds_no_fact_the_app_reads() {
        let mut polyfill = defining(&["p"], true);
        polyfill.install(None);
        polyfill.reprototype();
        let mut table = ModuleTable::default();
        for (file, accessors) in [
            ("src/App.tsx", defining(&["a"], false)),
            ("src/polyfills/p.ts", polyfill),
        ] {
            table.insert(
                PathBuf::from(file),
                ModuleFacts {
                    accessors,
                    ..Default::default()
                },
            );
        }
        let reads = |facts: &ProgramAccessors, file: &str, key: AccessKey<'static>| {
            (
                facts.read_in(Path::new(file)).may_run(key),
                facts.read_in(Path::new(file)).may_run_off_plain(key),
            )
        };
        let under =
            |foreign: &[&str]| table.accessor_names(&|f| foreign.iter().any(|g| f.starts_with(g)));

        // Nothing foreign: every reader reads the join of every file.
        let all = under(&[]);
        assert_eq!(
            reads(&all, "src/App.tsx", AccessKey::Named("x")),
            (true, true)
        );
        assert_eq!(
            reads(&all, "src/polyfills/p.ts", AccessKey::Named("x")),
            (true, true)
        );

        // The polyfill declared foreign: the app reads only its own names,
        // the polyfill's readers still read the whole program's.
        let split = under(&["src/polyfills"]);
        assert_eq!(
            reads(&split, "src/App.tsx", AccessKey::Named("a")),
            (true, false)
        );
        assert_eq!(
            reads(&split, "src/App.tsx", AccessKey::Named("x")),
            (false, false)
        );
        assert_eq!(
            reads(&split, "src/polyfills/p.ts", AccessKey::Named("x")),
            (true, true)
        );
        // A file the table does not know reads the app's.
        assert_eq!(
            reads(&split, "src/other.ts", AccessKey::Named("x")),
            (false, false)
        );
    }

    #[test]
    fn a_number_key_may_run_only_a_numeric_name_or_any() {
        let words = defining(&["length", "p"], false);
        assert!(!words.may_run(AccessKey::Number));
        assert!(words.may_run(AccessKey::Any));
        for n in [
            "0",
            "12",
            "-1",
            "1.5",
            "1e+21",
            "NaN",
            "Infinity",
            "-Infinity",
        ] {
            assert!(defining(&[n], false).may_run(AccessKey::Number), "{n}");
        }
        assert!(defining(&["p"], true).may_run(AccessKey::Number));
        let mut both = defining(&["p"], false);
        both.extend(&defining(&["3"], false));
        assert!(both.may_run(AccessKey::Number));
    }

    #[test]
    fn the_length_of_an_array_or_a_string_is_never_an_accessor() {
        let all = defining(&["length"], true);
        assert!(!all.may_run(AccessKey::member("length", true)));
        assert!(all.may_run(AccessKey::member("length", false)));
        assert!(all.may_run(AccessKey::member("size", true)));
    }

    #[test]
    fn a_re_export_chain_is_followed_to_the_definition() {
        let g = graph(&[
            (
                "/index.ts",
                ReExports {
                    named: vec![named("useB", "/mid.ts", "useA")],
                    ..Default::default()
                },
            ),
            ("/mid.ts", star(&["/def.ts"])),
        ]);
        let defines = |f: &Path, n: &str| f == Path::new("/def.ts") && n == "useA";
        assert_eq!(
            g.origin(Path::new("/index.ts"), "useB", &defines),
            Some((PathBuf::from("/def.ts"), "useA".to_string()))
        );
    }

    #[test]
    fn a_name_off_the_chain_is_not_found_elsewhere() {
        let g = graph(&[("/index.ts", star(&["/a.ts"]))]);
        let defines = |f: &Path, _: &str| f == Path::new("/elsewhere.ts");
        assert_eq!(g.origin(Path::new("/index.ts"), "useA", &defines), None);
    }

    #[test]
    fn two_star_targets_providing_the_name_are_ambiguous() {
        let g = graph(&[("/index.ts", star(&["/a.ts", "/b.ts"]))]);
        let defines = |f: &Path, _: &str| f != Path::new("/index.ts");
        assert_eq!(g.origin(Path::new("/index.ts"), "useA", &defines), None);
    }

    #[test]
    fn a_declared_name_shadows_a_star_re_export() {
        let mut r = star(&["/a.ts"]);
        r.declared.insert("useA".to_string());
        let g = graph(&[("/index.ts", r)]);
        let defines = |f: &Path, _: &str| f == Path::new("/a.ts");
        assert_eq!(g.origin(Path::new("/index.ts"), "useA", &defines), None);
    }

    /// `export { default } from "./def"` forwards the default, which a
    /// default import asks for as `default` (#495).
    #[test]
    fn a_default_import_follows_a_forwarded_default() {
        let def = ReExports {
            own_default: Some((PathBuf::from("/def.ts"), "useA".to_string())),
            ..Default::default()
        };
        let g = graph(&[
            (
                "/index.ts",
                ReExports {
                    named: vec![named("default", "/def.ts", "default")],
                    ..Default::default()
                },
            ),
            ("/def.ts", def),
        ]);
        let defines = |f: &Path, n: &str| f == Path::new("/def.ts") && n == "useA";
        assert_eq!(
            g.origin(Path::new("/index.ts"), "default", &defines),
            Some((PathBuf::from("/def.ts"), "useA".to_string()))
        );
    }

    /// A default that names its definition (`export default memo(Row)`,
    /// #64) is that definition; any other name, asked under the importing
    /// name, is no default (#495), and a name the module declares is its own.
    #[test]
    fn a_default_naming_its_definition_is_that_definition() {
        let mut r = ReExports {
            named: vec![named("default", "/row.tsx", "Row")],
            ..Default::default()
        };
        r.declared.insert("Card".to_string());
        let g = graph(&[("/memo-row.tsx", r)]);
        let defines = |f: &Path, n: &str| f == Path::new("/row.tsx") && n == "Row";
        assert_eq!(
            g.origin(Path::new("/memo-row.tsx"), "default", &defines),
            Some((PathBuf::from("/row.tsx"), "Row".to_string()))
        );
        assert_eq!(
            g.origin(Path::new("/memo-row.tsx"), "Anything", &defines),
            None
        );
        assert_eq!(g.origin(Path::new("/memo-row.tsx"), "Card", &defines), None);
    }

    /// A name a star re-export provides is that named export, not the default.
    #[test]
    fn a_star_provided_name_is_not_the_forwarded_default() {
        let mut r = star(&["/named.ts"]);
        r.named.push(named("default", "/def.ts", "default"));
        let g = graph(&[("/index.ts", r)]);
        let defines = |f: &Path, n: &str| f != Path::new("/index.ts") && n == "useA";
        assert_eq!(
            g.origin(Path::new("/index.ts"), "useA", &defines),
            Some((PathBuf::from("/named.ts"), "useA".to_string()))
        );
    }

    /// #494: `export *` never forwards a default, so a name asked through a
    /// star is never a target's default, however that target names it.
    #[test]
    fn a_star_never_forwards_a_default() {
        let forwarded = ReExports {
            named: vec![named("default", "/a.ts", "useA")],
            ..Default::default()
        };
        let g = graph(&[
            ("/index.ts", star(&["/a.ts", "/b.ts"])),
            ("/a.ts", forwarded),
        ]);
        let defines = |f: &Path, n: &str| {
            (f == Path::new("/a.ts") && n == "useA") || (f == Path::new("/b.ts") && n == "useB")
        };
        assert_eq!(
            g.origin(Path::new("/index.ts"), "useB", &defines),
            Some((PathBuf::from("/b.ts"), "useB".to_string()))
        );
        assert_eq!(g.origin(Path::new("/index.ts"), "useC", &defines), None);
    }

    /// #494: a module's own default answers a question for `default`, and
    /// only that one: any other name it does not define stays unresolved.
    #[test]
    fn the_own_default_answers_only_default() {
        let g = graph(&[(
            "/page.tsx",
            ReExports {
                own_default: Some((PathBuf::from("/page.tsx"), "Page".to_string())),
                ..Default::default()
            },
        )]);
        let defines = |f: &Path, n: &str| f == Path::new("/page.tsx") && n == "Page";
        assert_eq!(
            g.origin(Path::new("/page.tsx"), "default", &defines),
            Some((PathBuf::from("/page.tsx"), "Page".to_string()))
        );
        assert_eq!(g.origin(Path::new("/page.tsx"), "Other", &defines), None);
    }

    #[test]
    fn a_re_export_cycle_terminates() {
        let g = graph(&[("/a.ts", star(&["/b.ts"])), ("/b.ts", star(&["/a.ts"]))]);
        assert_eq!(g.origin(Path::new("/a.ts"), "useA", &|_, _| false), None);
    }

    fn table() -> ModuleTable {
        // page → panel → button, and page → server-util.
        // Only `panel` declares "use client".
        let mut t = ModuleTable::default();
        t.insert(
            PathBuf::from("/app/page.tsx"),
            facts(&[], &["/ui/panel.tsx", "/lib/server-util.ts"]),
        );
        t.insert(
            PathBuf::from("/ui/panel.tsx"),
            facts(&["use client"], &["/ui/button.tsx"]),
        );
        t.insert(PathBuf::from("/ui/button.tsx"), facts(&[], &[]));
        t.insert(PathBuf::from("/lib/server-util.ts"), facts(&[], &[]));
        t
    }

    #[test]
    fn declares_reads_the_file_s_own_prologue() {
        let t = table();
        assert!(t.declares(Path::new("/ui/panel.tsx"), "use client"));
        assert!(!t.declares(Path::new("/ui/button.tsx"), "use client"));
        // Unknown file: no proof, not a proven negative — same answer shape.
        assert!(!t.declares(Path::new("/nope.tsx"), "use client"));
    }

    #[test]
    fn any_declares_gates_on_the_whole_program() {
        assert!(table().any_declares("use client"));
        assert!(!table().any_declares("use server"));
        assert!(!ModuleTable::default().any_declares("use client"));
    }

    #[test]
    fn reachable_from_walks_forward_edges() {
        let t = table();
        let r = t.reachable_from([Path::new("/app/page.tsx")], None);
        assert_eq!(r.len(), 4, "page + panel + button + server-util");
        assert_eq!(
            t.reachable_from([Path::new("/ui/button.tsx")], None).len(),
            1
        );
    }

    #[test]
    fn a_boundary_stops_the_walk_and_excludes_the_boundary_itself() {
        let r = table().reachable_from([Path::new("/app/page.tsx")], Some("use client"));
        assert!(r.contains(Path::new("/app/page.tsx")));
        assert!(r.contains(Path::new("/lib/server-util.ts")));
        assert!(
            !r.contains(Path::new("/ui/panel.tsx")),
            "declares the boundary"
        );
        assert!(
            !r.contains(Path::new("/ui/button.tsx")),
            "behind the boundary: not reached through this walk"
        );
    }

    #[test]
    fn a_seed_that_is_itself_a_boundary_yields_nothing() {
        let r = table().reachable_from([Path::new("/ui/panel.tsx")], Some("use client"));
        assert!(r.is_empty());
    }

    #[test]
    fn walk_terminates_on_import_cycles() {
        let mut t = ModuleTable::default();
        t.insert(PathBuf::from("/a.tsx"), facts(&[], &["/b.tsx"]));
        t.insert(PathBuf::from("/b.tsx"), facts(&[], &["/a.tsx"]));
        assert_eq!(t.reachable_from([Path::new("/a.tsx")], None).len(), 2);
    }

    #[test]
    fn empty_table_answers_unknown_everywhere() {
        let t = ModuleTable::default();
        assert!(t.is_empty());
        assert!(!t.any_declares("use client"));
        assert!(t.facts(Path::new("/a.tsx")).is_none());
    }
}
