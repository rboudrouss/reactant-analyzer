//! File discovery and import resolution extension points.
//!
//! Default implementations cover the common case: recursive `*.ts*` discovery
//! plus relative imports with `.ts`/`.tsx`/index fallbacks.
//! See `docs/plugins.md` for an end-to-end plugin example.
//!
//! All filesystem access goes through the [`FileSystem`] seam (ADR-022 §6):
//! the defaults are `std::fs`-backed via [`OsFileSystem`]; the WASM build
//! runs the same code over a [`MemFileSystem`].

pub mod closure;
pub mod filesystem;
pub mod gitignore;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{
    engine::{
        ComponentRegistry, Config, FunctionRegistry, HookRegistry, ProgramAnalysisResult,
        RootStrategy, analyze_program_defining,
    },
    ir::{
        FileTable, ModuleConstInit, ModuleTable, component::ComponentIR, function_ir::FunctionIR,
        hook_ir::HookIR,
    },
    lowering::{
        ResolvedImport, lower_program_with_resolver, utility_lowerer::lower_utilities_with_resolver,
    },
};

pub use closure::import_closure;
pub use filesystem::{FileSystem, MemFileSystem, OsFileSystem};
pub use gitignore::GitignoreStack;

pub trait FileDiscoverer: Send + Sync {
    fn discover(&self, root: &Path) -> Vec<PathBuf>;
}

pub trait ImportResolver: Send + Sync {
    /// Resolve a relative specifier from `from` to an absolute path.
    /// Returns `None` for package imports (non-relative specifiers) or
    /// unresolvable paths.
    fn resolve(&self, from: &Path, specifier: &str) -> Option<PathBuf>;

    /// Whether the file `resolve` answers stands in for a package's compiled
    /// entry (build output the checkout does not hold, #48): its code is the
    /// source's, its module directives are the build's, which the source does
    /// not show (a bundler `"use client"` banner).
    fn is_compiled_entry(&self, _from: &Path, _specifier: &str) -> bool {
        false
    }
}

pub struct DefaultFileDiscoverer {
    fs: Arc<dyn FileSystem>,
    /// `--exclude-dir` / `excludeDirs`, matched by bare name at any depth.
    /// Non-empty *replaces* both fallbacks rather than adding to them: the
    /// setting is an answer to "what is not source here", and a list that
    /// silently kept the built-in names would make `dist` unwalkable.
    exclude_dirs: Vec<String>,
}

pub struct DefaultImportResolver {
    fs: Arc<dyn FileSystem>,
}

impl DefaultFileDiscoverer {
    pub fn new(fs: Arc<dyn FileSystem>) -> Self {
        DefaultFileDiscoverer {
            fs,
            exclude_dirs: Vec::new(),
        }
    }

    /// Replace the default exclusions with an explicit list of directory
    /// names. Empty means "no list configured" — the default policy stands.
    pub fn with_exclude_dirs(mut self, names: Vec<String>) -> Self {
        self.exclude_dirs = names;
        self
    }
}

impl Default for DefaultFileDiscoverer {
    fn default() -> Self {
        Self::new(Arc::new(OsFileSystem))
    }
}

impl DefaultImportResolver {
    pub fn new(fs: Arc<dyn FileSystem>) -> Self {
        DefaultImportResolver { fs }
    }
}

impl Default for DefaultImportResolver {
    fn default() -> Self {
        Self::new(Arc::new(OsFileSystem))
    }
}

// ── Resolver combinators ─────────────────────────────────────────────────────

/// Try each resolver in order; the first one to resolve the specifier wins.
///
/// The "wrap another resolver and fall back to it" shape was being hand-written
/// at every site that needed two schemes at once (`TsconfigPathsResolver` keeps
/// its own `fallback` field, and the plugin guide told you to build one). One
/// combinator instead, so a chain is a value rather than a new `impl`.
///
/// An empty chain resolves nothing — it is `None`, not a panic.
pub struct ChainResolver(Vec<Box<dyn ImportResolver>>);

impl ChainResolver {
    pub fn new(resolvers: Vec<Box<dyn ImportResolver>>) -> Self {
        ChainResolver(resolvers)
    }
}

impl ImportResolver for ChainResolver {
    fn resolve(&self, from: &Path, specifier: &str) -> Option<PathBuf> {
        self.0.iter().find_map(|r| r.resolve(from, specifier))
    }

    fn is_compiled_entry(&self, from: &Path, specifier: &str) -> bool {
        self.0
            .iter()
            .find(|r| r.resolve(from, specifier).is_some())
            .is_some_and(|r| r.is_compiled_entry(from, specifier))
    }
}

/// Per-file resolution: route by the *importing* file's location.
///
/// A run used to have exactly one `ImportResolver`, which is wrong for a
/// monorepo — `packages/ui` and `apps/web` genuinely resolve the same
/// specifier to different files, and the only way to express that was to
/// hand-roll the dispatch inside a custom impl.
///
/// The scope whose root is the **longest** prefix of the importing file wins,
/// so a nested package overrides its parent; a file under no scope goes to
/// `fallback`. Same longest-prefix discipline as tsconfig `paths`. Roots and
/// importing files are compared normalized, so `./app` scopes `app/x.ts`.
pub struct ScopedResolver {
    scopes: Vec<(PathBuf, Box<dyn ImportResolver>)>,
    fallback: Box<dyn ImportResolver>,
}

impl ScopedResolver {
    pub fn new(fallback: Box<dyn ImportResolver>) -> Self {
        ScopedResolver {
            scopes: Vec::new(),
            fallback,
        }
    }

    /// Route imports written in files under `root` through `resolver`.
    pub fn scope(mut self, root: impl Into<PathBuf>, resolver: Box<dyn ImportResolver>) -> Self {
        self.scopes.push((normalize(&root.into()), resolver));
        self
    }

    /// The resolver governing imports written in `from`.
    fn scope_of(&self, from: &Path) -> &dyn ImportResolver {
        let file = normalize(from);
        self.scopes
            .iter()
            .filter(|(root, _)| file.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
            .map(|(_, r)| r.as_ref())
            .unwrap_or(self.fallback.as_ref())
    }
}

impl ImportResolver for ScopedResolver {
    fn resolve(&self, from: &Path, specifier: &str) -> Option<PathBuf> {
        self.scope_of(from).resolve(from, specifier)
    }

    fn is_compiled_entry(&self, from: &Path, specifier: &str) -> bool {
        self.scope_of(from).is_compiled_entry(from, specifier)
    }
}

// ── Plugin-facing high-level entry points ────────────────────────────────────

/// A file the parser or the filesystem complained about.
///
/// The two cases are not equally serious, and the caller cannot tell them apart
/// from the message alone: a recovered syntax error is noise, while a dropped
/// file means every finding it held is a silent false negative — the direction
/// the project forbids. Hence `analyzed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub file: PathBuf,
    pub message: String,
    /// `true` when the parser recovered and the file was still lowered;
    /// `false` when the file was dropped from the run (read error, or a parser
    /// panic that leaves the program empty).
    pub analyzed: bool,
}

/// Source type for a path, by extension.
///
/// `.js` and `.jsx` are JSX-enabled: the React ecosystem routinely puts JSX in
/// `.js` (Babel, CRA, Docusaurus), and JSX in a non-JSX source type makes the
/// parser *panic*, which drops the whole file — three real excalidraw
/// components were lost that way. Module kind stays unambiguous so a `.js` that
/// is a CommonJS script and one that uses `import.meta` both parse.
///
/// TypeScript is the exception that cannot share the flag: `<T>expr` is a type
/// assertion in `.ts` and a JSX element in `.tsx`, so the two must stay split.
///
/// `pub`: this mapping decides whether a file is analysed at all, so no caller
/// gets to keep a private copy of it that can drift.
pub fn source_type_for(path: &Path) -> oxc_span::SourceType {
    use oxc_span::SourceType;
    match path.extension().and_then(|e| e.to_str()) {
        Some("tsx") => SourceType::tsx(),
        Some("ts") | Some("mts") | Some("cts") => SourceType::ts(),
        _ => SourceType::unambiguous().with_jsx(true),
    }
}

/// Output of the parse+lower phase over a set of files, before any analysis.
///
/// Produced by [`lower_files`]; consumed by [`analyze_lowered`]. Splitting the
/// pipeline here lets callers inspect the lowered IR (component names, files,
/// hook counts) before running the fixpoint — the CLI uses this to build its
/// display-name → file map.
pub struct LoweredProgram {
    pub components: Vec<ComponentIR>,
    pub hooks: Vec<HookIR>,
    pub utilities: Vec<FunctionIR>,
    /// Number of files successfully parsed and lowered.
    pub file_count: usize,
    /// Files that hit a read or parse error, with the first message. A read
    /// error or a parser panic means the file was skipped; a *recovered*
    /// syntax error means the file was still lowered from a partial AST, so
    /// this list is a report channel, not a skip list — [`ParseError::analyzed`]
    /// says which of the two happened.
    /// Not printed here — the caller decides how to report them.
    pub parse_errors: Vec<ParseError>,
    /// `FileId ↔ path` interning table shared by every span produced during
    /// this lowering (ADR-019). Moved into the analysis result by
    /// [`analyze_lowered`].
    pub file_table: FileTable,
    /// Per-file directive prologue and resolved import edges (ADR-026 §1).
    /// Moved into the analysis result by [`analyze_lowered`].
    pub module_table: ModuleTable,
    /// Utility import edges (ADR-027 §3): `(importing file, local name) →
    /// (defining file, exported name)` for every resolved import that points
    /// at a lowered utility. Consumed by
    /// [`crate::engine::FunctionRegistry::from_functions_and_imports`].
    pub utility_imports: Vec<((PathBuf, String), (PathBuf, String))>,
    /// The construction body of every class a module defines at top level
    /// (#335), named by the class.
    pub classes: Vec<FunctionIR>,
    /// The import edges that point at one of `classes`, as
    /// [`Self::utility_imports`] for utilities.
    pub class_imports: Vec<((PathBuf, String), (PathBuf, String))>,
    /// Every lowered file's module `const`s of known kind, the contexts it
    /// imports from another analysed file included: what a body written in
    /// the file reads its free names as, wherever it is inlined (#354).
    /// Each component of a file shares that file's table.
    pub module_consts: HashMap<PathBuf, Arc<HashMap<String, ModuleConstInit>>>,
    /// The contexts only the program reads and provides (#28).
    pub contexts: crate::engine::contexts::ProgramContexts,
}

/// Parse and lower an explicit list of files with the given `ImportResolver`.
/// Reads through `std::fs`; the seam-aware form is [`lower_files_with`].
pub fn lower_files(files: &[PathBuf], resolver: &dyn ImportResolver) -> LoweredProgram {
    lower_files_with(&OsFileSystem, files, resolver)
}

/// Parse and lower an explicit list of files, reading sources through `fs`.
///
/// Read/parse failures don't abort the run: they are recorded in
/// [`LoweredProgram::parse_errors`]. The file is only skipped when nothing can
/// be lowered from it (read error, or a parser panic that leaves the program
/// empty); a syntax error the parser recovered from is reported and analysed.
pub fn lower_files_with(
    fs: &dyn FileSystem,
    files: &[PathBuf],
    resolver: &dyn ImportResolver,
) -> LoweredProgram {
    use oxc_allocator::Allocator;
    use oxc_parser::{ParseOptions, Parser as OxcParser};

    let mut lowered = LoweredProgram {
        components: Vec::new(),
        hooks: Vec::new(),
        utilities: Vec::new(),
        file_count: 0,
        parse_errors: Vec::new(),
        file_table: FileTable::default(),
        module_table: ModuleTable::default(),
        utility_imports: Vec::new(),
        classes: Vec::new(),
        class_imports: Vec::new(),
        module_consts: HashMap::new(),
        contexts: Default::default(),
    };
    let mut context_defaults: HashMap<PathBuf, HashMap<String, Option<crate::ir::expr::Prim>>> =
        HashMap::new();
    // Per-file module consts and resolved imports, for the cross-file pass
    // below: a context is only provable once every file has been scanned.
    let mut consts: HashMap<PathBuf, HashMap<String, ModuleConstInit>> = HashMap::new();
    let mut file_imports: Vec<(PathBuf, HashMap<String, ResolvedImport>)> = Vec::new();
    // Hooks bound to a module call's value, and what each file's hook
    // extraction reads: the function called may be another file's (#344).
    let mut hook_names = HashMap::new();
    let mut hook_values = Vec::new();

    for path in files {
        // One spelling for every registry key. `discover` hands back paths
        // rooted the way the user typed them (`./b/W.tsx` for `reactant .`)
        // while `ImportResolver::resolve` answers in normalized form, so a
        // `(file, name)` lookup built from a resolved import missed every
        // time the run was invoked with a `.`-prefixed root — silently, and
        // for imports, hooks, contexts and utilities alike.
        let path = &normalize(path);
        let source = match fs.read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                lowered.parse_errors.push(ParseError {
                    file: path.clone(),
                    message: e,
                    analyzed: false,
                });
                continue;
            }
        };
        let alloc = Allocator::default();
        let ret = OxcParser::new(&alloc, &source, source_type_for(path))
            .with_options(ParseOptions::default())
            .parse();
        // `panicked` is oxc's only "this AST is unusable" signal (the program
        // is empty). The parser recovers from every other syntax error and
        // still returns a lowerable program, so skipping on a non-empty
        // diagnostic list would drop whole files from the analysis — a
        // forbidden false negative, and a growing one: oxc keeps moving TS
        // semantic checks into the parser.
        if ret.panicked || !ret.diagnostics.is_empty() {
            lowered.parse_errors.push(ParseError {
                file: path.clone(),
                message: ret
                    .diagnostics
                    .first()
                    .map(|d| d.message.to_string())
                    .unwrap_or_else(|| "the parser produced no usable program".to_string()),
                analyzed: !ret.panicked,
            });
        }
        if ret.panicked {
            continue;
        }
        lowered.components.extend(lower_program_with_resolver(
            &ret.program,
            &source,
            path,
            &mut lowered.file_table,
            resolver,
        ));
        let (hooks, names, values) = crate::lowering::lower_file_hooks(
            &ret.program,
            &source,
            path,
            &mut lowered.file_table,
            resolver,
        );
        lowered.hooks.extend(hooks);
        hook_names.insert(path.clone(), names);
        hook_values.extend(values);
        lowered.utilities.extend(lower_utilities_with_resolver(
            &ret.program,
            &source,
            path,
            &mut lowered.file_table,
            resolver,
        ));
        lowered
            .classes
            .extend(crate::lowering::lower_classes_with_resolver(
                &ret.program,
                &source,
                path,
                &mut lowered.file_table,
                resolver,
            ));
        lowered.module_table.insert(
            path.clone(),
            crate::lowering::collect_module_facts(
                &ret.program,
                path,
                resolver,
                &crate::ir::SourceMap::new(&source, lowered.file_table.intern(path)),
            ),
        );
        consts.insert(
            path.clone(),
            crate::lowering::module_consts(&ret.program, path),
        );
        context_defaults.insert(
            path.clone(),
            crate::lowering::context_defaults(&ret.program),
        );
        file_imports.push((
            path.clone(),
            crate::lowering::build_resolved_imports(&ret.program, path, resolver),
        ));
        lowered.file_count += 1;
    }

    resolve_made_objects(&lowered, &mut consts, &file_imports);
    let graph = lowered.module_table.re_export_graph();
    let callable = |file: &Path, name: &str| {
        program_function(&lowered.utilities, &file_imports, &graph, file, name)
            .is_some_and(|f| !reads_this(&f.body_cfg))
    };
    let consts = resolve_module_objects(&lowered.module_table, consts, &callable);
    resolve_imported_contexts(&mut lowered, consts, &file_imports);
    resolve_imported_utilities(&mut lowered, &file_imports);
    lowered.hooks.extend(crate::lowering::lower_hook_values(
        &hook_values,
        &lowered.utilities,
        &hook_names,
        &file_imports,
        &lowered.module_table.re_export_graph(),
    ));
    lowered.contexts = resolve_closed_contexts(&lowered, &context_defaults);
    lowered
}

/// The contexts only the program reads and provides (#28,
/// [`crate::engine::contexts`]): a context a module `const` binds to React's
/// `createContext`, every use of which, in every file and through any
/// barrel, is React's — the first argument of `useContext` that the hook
/// extraction reads as that hook (one hook entry per call), the type of an
/// element (`<X>`, `<X.Provider>`), a write of its `displayName`. Any other
/// use — a value, a receiver, another write, `use(X)`, `<X.Consumer>`, a
/// member of a namespace import, a namespace object of its file handed on, a
/// `useContext` call in a body no hook entry stands for — may let code the
/// analysis does not run read or provide it.
fn resolve_closed_contexts(
    lowered: &LoweredProgram,
    defaults: &HashMap<PathBuf, HashMap<String, Option<crate::ir::expr::Prim>>>,
) -> crate::engine::contexts::ProgramContexts {
    use crate::engine::contexts::{ClosedContext, ProgramContexts};
    use crate::ir::module::ConstUseKind;
    use crate::ir::{FileId, SourceRange};
    use std::collections::BTreeSet;
    type Key = (PathBuf, String);
    let table = &lowered.module_table;
    let graph = table.re_export_graph();
    let declares = |file: &Path, name: &str| {
        table
            .facts(file)
            .is_some_and(|f| f.bindings.iter().any(|b| b == name))
    };
    let mut closed: HashMap<Key, ClosedContext> = HashMap::new();
    for (file, consts) in &lowered.module_consts {
        for (name, init) in consts.iter() {
            if let ModuleConstInit::Context(id) = init
                && id.origin_file == *file
                && id.origin_name == *name
            {
                let default = defaults
                    .get(file)
                    .and_then(|d| d.get(name))
                    .cloned()
                    .flatten();
                closed.insert(
                    (file.clone(), name.clone()),
                    ClosedContext {
                        providers: BTreeSet::new(),
                        default,
                    },
                );
            }
        }
    }
    let mut open: HashSet<Key> = HashSet::new();
    let (uses, opened) = table.const_uses();
    for f in &opened {
        for key in closed.keys() {
            let reexported = graph
                .origin(f, &key.1, &declares)
                .is_some_and(|origin| origin == *key);
            if key.0 == *f || reexported {
                open.insert(key.clone());
            }
        }
    }
    let mut reads: HashMap<(Key, FileId), usize> = HashMap::new();
    for u in &uses {
        let Some(context) = closed.get_mut(&u.key) else {
            continue;
        };
        let path: Vec<&str> = u.path.iter().map(String::as_str).collect();
        let react = match (u.of.kind, &path[..], u.of.at) {
            (ConstUseKind::ContextRead, [], Some(at)) => {
                *reads.entry((u.key.clone(), at.file)).or_default() += 1;
                true
            }
            (ConstUseKind::Element, [] | ["Provider"], Some(at)) => {
                context.providers.insert(at);
                true
            }
            (ConstUseKind::Write, ["displayName"], _) => true,
            _ => false,
        };
        if !react {
            open.insert(u.key.clone());
        }
    }
    // The hook entries that read each context, by the statement each is
    // written in: one per call the scan saw, or a call no entry stands for.
    let mut entries: HashMap<(Key, FileId), BTreeSet<SourceRange>> = HashMap::new();
    let definitions = lowered
        .components
        .iter()
        .map(|c| (c.file.as_path(), &c.hooks))
        .chain(lowered.hooks.iter().map(|h| (h.body_file(), &h.hooks)));
    for (file, hooks) in definitions {
        let Some(consts) = lowered.module_consts.get(file) else {
            continue;
        };
        for hook in hooks.iter() {
            let Some(id) = context_read(hook, consts) else {
                continue;
            };
            let key = (id.origin_file.clone(), id.origin_name.clone());
            match hook.span() {
                Some(span) => {
                    entries.entry((key, span.file)).or_default().insert(span);
                }
                None => {
                    open.insert(key);
                }
            }
        }
    }
    for (at, spans) in &entries {
        if reads.get(at) != Some(&spans.len()) {
            open.insert(at.0.clone());
        }
    }
    for (at, n) in &reads {
        if entries.get(at).map(BTreeSet::len) != Some(*n) {
            open.insert(at.0.clone());
        }
    }
    ProgramContexts::new(
        closed
            .into_iter()
            .filter(|(key, _)| !open.contains(key))
            .map(|((origin_file, origin_name), c)| {
                (
                    crate::ir::ContextId {
                        origin_file,
                        origin_name,
                    },
                    c,
                )
            })
            .collect(),
    )
}

/// The context `hook` reads, when it is React's `useContext` of a name
/// `consts` proves a context.
pub(crate) fn context_read<'c>(
    hook: &crate::ir::HookEntry,
    consts: &'c HashMap<String, ModuleConstInit>,
) -> Option<&'c crate::ir::ContextId> {
    let crate::ir::HookEntry::Custom {
        name,
        args,
        import_source,
        ..
    } = hook
    else {
        return None;
    };
    if name != "useContext" || import_source.as_deref() != Some("react") {
        return None;
    }
    let Some(crate::ir::Expr::Var(v)) = args.first().map(crate::ir::Expr::peel_ts) else {
        return None;
    };
    match consts.get(v) {
        Some(ModuleConstInit::Context(id)) => Some(id),
        _ => None,
    }
}

/// The module `const`s a program function made ([`ModuleConstInit::Made`],
/// #422), in their file's table and, one level, in the tables of the files
/// that import them as contexts are (#49): `const X = f(…)` where `f` is the
/// file's own utility, nothing writes `f`, every return of `f` is an object
/// literal ([`made_object`]) and no use of `X` in any file can change the
/// object ([`made_exposed`]). Every other such `const` stays out of the
/// table: ⊤, as before.
fn resolve_made_objects(
    lowered: &LoweredProgram,
    consts: &mut HashMap<PathBuf, HashMap<String, ModuleConstInit>>,
    file_imports: &[(PathBuf, HashMap<String, ResolvedImport>)],
) {
    let table = &lowered.module_table;
    let (uses, opened) = table.const_uses();
    let graph = table.re_export_graph();
    let declares = |file: &Path, name: &str| {
        table
            .facts(file)
            .is_some_and(|f| f.bindings.iter().any(|b| b == name))
    };
    // The files whose every binding a namespace object handed on may change.
    let opened_key = |key: &(PathBuf, String)| {
        opened.iter().any(|f| {
            *f == key.0
                || graph
                    .origin(f, &key.1, &declares)
                    .is_some_and(|origin| origin == *key)
        })
    };
    let written = |key: &(PathBuf, String)| {
        uses.iter()
            .any(|u| u.key == *key && u.of.kind == crate::ir::module::ConstUseKind::Write)
    };
    let mut paths: Vec<&PathBuf> = table.paths().collect();
    paths.sort();
    let mut made: HashMap<(PathBuf, String), Arc<crate::ir::MadeObject>> = HashMap::new();
    for file in paths {
        let Some(facts) = table.facts(file) else {
            continue;
        };
        for (name, factory) in &facts.made_consts {
            let key = (file.clone(), name.clone());
            let factory_key = (file.clone(), factory.clone());
            let Some(f) = lowered
                .utilities
                .iter()
                .find(|u| u.file == *file && u.name == *factory)
            else {
                continue;
            };
            if written(&factory_key) || opened_key(&factory_key) || opened_key(&key) {
                continue;
            }
            let Some(obj) = made_object(f, facts) else {
                continue;
            };
            if !made_exposed(&key, &obj, &uses) {
                made.insert(key, Arc::new(obj));
            }
        }
    }
    for ((file, name), obj) in &made {
        consts
            .entry(file.clone())
            .or_default()
            .insert(name.clone(), ModuleConstInit::Made(Arc::clone(obj)));
    }
    let made_here = |f: &Path, n: &str| made.contains_key(&(f.to_path_buf(), n.to_string()));
    for (file, imports) in file_imports {
        for (local, origin) in imports {
            let Some(key) = graph.origin(&origin.file, &origin.imported, &made_here) else {
                continue;
            };
            if let Some(obj) = made.get(&key) {
                consts
                    .entry(file.clone())
                    .or_default()
                    .insert(local.clone(), ModuleConstInit::Made(Arc::clone(obj)));
            }
        }
    }
}

/// The object the utility `f` returns, when every return of it is an
/// object literal whose keys are names (no spread, no accessor, no computed
/// key, no `__proto__`), at least one return is, and no function member
/// reads `this` or a top-level name of `facts`' file but through the
/// function's own names (which may hold anything: the analysis does not run
/// the module's load). Numbered as `f`'s body is: each analysis grafts it.
/// The function of the program the name `name` denotes in `file`: one the
/// file defines, else the one an import of the file names, fail closed as a
/// call's callee resolves (ADR-027 §3).
pub(crate) fn program_function<'f>(
    utilities: &'f [FunctionIR],
    file_imports: &[(PathBuf, HashMap<String, ResolvedImport>)],
    graph: &crate::ir::module::ReExportGraph,
    file: &Path,
    name: &str,
) -> Option<&'f FunctionIR> {
    let defined = |f: &Path, n: &str| utilities.iter().find(|u| u.file == f && u.name == n);
    defined(file, name).or_else(|| {
        let origin = file_imports
            .iter()
            .find(|(f, _)| f == file)
            .and_then(|(_, imports)| imports.get(name))?;
        let defines = |f: &Path, n: &str| defined(f, n).is_some();
        let (f, n) = graph.origin(&origin.file, &origin.imported, &defines)?;
        defined(&f, &n)
    })
}

/// Does a call of the body `body` read its `this`: the body itself, or an
/// arrow nested in it?
pub(crate) fn reads_this(body: &crate::ir::CFG) -> bool {
    let mut read = std::collections::HashSet::new();
    body.for_each_expr(&mut |e| crate::ir::free_vars::collect_used_vars(e, &mut read));
    read.contains(crate::ir::expr::THIS)
}

fn made_object(f: &FunctionIR, facts: &crate::ir::ModuleFacts) -> Option<crate::ir::MadeObject> {
    use crate::ir::{Expr, cfg::Terminator};
    let mut returns = Vec::new();
    let mut order: Vec<_> = f.body_cfg.blocks.keys().copied().collect();
    order.sort();
    for b in order {
        if let Terminator::Return(e, _) = &f.body_cfg.blocks[&b].term {
            match e.peel_ts() {
                lit @ Expr::ObjectLit { .. } => returns.push(lit.clone()),
                _ => return None,
            }
        }
    }
    if returns.is_empty() {
        return None;
    }
    // The function's own code builds what its methods capture from
    // builtins alone: no function literal but the methods, no call, a
    // `new` only of a global's name. So a captured name holds no program
    // function but what a method's argument put in it, through a call or a
    // write on a value the analysis does not place, which hands it over
    // there.
    let top_level = |v: &str| {
        facts.bindings.iter().any(|b| b == v) || facts.imported.iter().any(|(l, _, _)| l == v)
    };
    fn builds_from_builtins(e: &Expr, top_level: &dyn Fn(&str) -> bool) -> bool {
        match e {
            Expr::FnLit { .. } | Expr::Call { .. } => false,
            Expr::New { fn_, args, .. } => {
                matches!(fn_.peel_ts(), Expr::Var(c) if !top_level(c))
                    && args.iter().all(|a| builds_from_builtins(a, top_level))
            }
            other => {
                let mut ok = true;
                other.for_each_child(&mut |c| ok = ok && builds_from_builtins(c, top_level));
                ok
            }
        }
    }
    for block in f.body_cfg.blocks.values() {
        let mut ok = true;
        for stmt in &block.stmts {
            stmt.for_each_expr(&mut |e| ok = ok && builds_from_builtins(e, &top_level));
        }
        match &block.term {
            Terminator::Return(e, _) => {
                if let Expr::ObjectLit { fields, .. } = e.peel_ts() {
                    ok = ok
                        && fields.iter().all(|(_, v)| {
                            matches!(v.peel_ts(), Expr::FnLit { .. })
                                || builds_from_builtins(v, &top_level)
                        });
                }
            }
            Terminator::Branch { cond, .. } => {
                ok = ok && builds_from_builtins(cond, &top_level);
            }
            _ => {}
        }
        if !ok {
            return None;
        }
    }
    // The function's own names: its parameters, and what its body declares
    // at its own level (an assignment there may be a top-level name's).
    let own = |v: &str| {
        f.params.iter().any(|p| p == v)
            || f.body_cfg.blocks.values().any(|b| {
                b.stmts
                    .iter()
                    .any(|s| matches!(s, crate::ir::Stmt::Let { var, .. } if var == v))
            })
    };
    let mut literals = Vec::new();
    for lit in returns {
        let Expr::ObjectLit { id, fields } = lit else {
            return None;
        };
        let mut members = Vec::new();
        for (key, val) in fields {
            if crate::ir::expr::is_synthetic_key(&key) || key == "__proto__" {
                return None;
            }
            let method = match val.peel_ts() {
                Expr::FnLit {
                    id,
                    params,
                    body_cfg,
                } => {
                    // `this`, which a method's preamble binds to the
                    // call's receiver, an arrow nested in it reads too.
                    if reads_this(body_cfg) {
                        return None;
                    }
                    let free = crate::ir::free_vars::compute_free_vars(body_cfg);
                    let mut captures = Vec::new();
                    let mut module = Vec::new();
                    for v in free {
                        if own(&v) {
                            captures.push(v);
                        } else if top_level(&v) {
                            module.push(v);
                        }
                    }
                    captures.sort();
                    // A captured name holds what the function built: no
                    // method writes one. A binding of the file the method
                    // reads is that file's (the fixpoint renames it where
                    // the method runs in another file's component), which
                    // no method assigns either: the write would be the
                    // module's, which the method's run does not hold.
                    if assigns_any(body_cfg, &captures) || assigns_any(body_cfg, &module) {
                        return None;
                    }
                    Some(crate::ir::MadeMethod {
                        id: *id,
                        params: params.clone(),
                        body_cfg: Arc::clone(body_cfg),
                        captures,
                    })
                }
                _ => None,
            };
            members.push((key, method));
        }
        literals.push(crate::ir::MadeLiteral { id, members });
    }
    Some(crate::ir::MadeObject {
        file: f.file.clone(),
        literals,
        span: crate::ir::graft_spans(&f.body_cfg, &[]),
    })
}

/// Does `cfg`, nested functions included, assign one of `names`?
fn assigns_any(cfg: &crate::ir::CFG, names: &[crate::ir::Var]) -> bool {
    fn expr(e: &crate::ir::Expr, names: &[crate::ir::Var]) -> bool {
        match e {
            crate::ir::Expr::FnLit { body_cfg, .. } => assigns_any(body_cfg, names),
            other => {
                let mut hit = false;
                other.for_each_child(&mut |c| hit = hit || expr(c, names));
                hit
            }
        }
    }
    cfg.blocks.values().any(|b| {
        b.stmts.iter().any(|s| {
            let mut hit = matches!(s, crate::ir::Stmt::Assign { var, .. } if names.contains(var));
            s.for_each_expr(&mut |e| hit = hit || expr(e, names));
            hit
        })
    }) || {
        let mut hit = false;
        cfg.for_each_expr(&mut |e| hit = hit || expr(e, names));
        hit
    }
}

/// Can a use of the module `const` `key`, holding `obj`, change the object?
/// A write rooted at it; the `const` read as a value; a call through it of
/// anything but one of its methods (a method of `Object.prototype` may
/// define or replace a member). A member read, a method read as a value, a
/// call through a member's value, is no change of the object: a method
/// reads no `this` ([`made_object`]) and a member that is no method is
/// read ⊤.
fn made_exposed(
    key: &(PathBuf, String),
    obj: &crate::ir::MadeObject,
    uses: &[crate::ir::module::ResolvedUse<'_>],
) -> bool {
    use crate::ir::module::ConstUseKind;
    uses.iter()
        .filter(|u| u.key == *key)
        .any(|u| match u.of.kind {
            ConstUseKind::Write => true,
            ConstUseKind::Value | ConstUseKind::ContextRead | ConstUseKind::Element => {
                u.path.is_empty()
            }
            ConstUseKind::Receiver => {
                u.path.is_empty() && !u.of.member.as_deref().is_some_and(|m| obj.method(m))
            }
        })
}

/// Record the import edges that point at lowered utilities (ADR-027 §3), so
/// `FunctionRegistry::resolve` can answer `(caller file, local name)` for an
/// imported — possibly aliased — utility. One level, like every other
/// cross-file resolution (#49).
fn resolve_imported_utilities(
    lowered: &mut LoweredProgram,
    file_imports: &[(PathBuf, HashMap<String, ResolvedImport>)],
) {
    let graph = lowered.module_table.re_export_graph();
    lowered.utility_imports = import_edges(&lowered.utilities, file_imports, &graph);
    // A class is reached by name as a utility is (#335).
    lowered.class_imports = import_edges(&lowered.classes, file_imports, &graph);
}

/// The resolved imports that point at one of `defined`: `(importing file,
/// local name) → (defining file, name there)`, through the module graph — a
/// default import reaches the file's default, a name a barrel forwards its
/// definition; what the graph does not reach is no edge (#495).
fn import_edges(
    defined: &[FunctionIR],
    file_imports: &[(PathBuf, HashMap<String, ResolvedImport>)],
    graph: &crate::ir::module::ReExportGraph,
) -> Vec<((PathBuf, String), (PathBuf, String))> {
    let defined: HashSet<(&Path, &str)> = defined
        .iter()
        .map(|f| (f.file.as_path(), f.name.as_str()))
        .collect();
    let defines = |f: &Path, n: &str| defined.contains(&(f, n));
    let mut edges = Vec::new();
    for (file, imports) in file_imports {
        for (local, origin) in imports {
            if let Some(target) = graph.origin(&origin.file, &origin.imported, &defines) {
                edges.push(((file.clone(), local.clone()), target));
            }
        }
    }
    // HashMap iteration order is seed-dependent; the registry map is
    // order-insensitive but the stored Vec should not be.
    edges.sort();
    edges
}

/// The module object constants the program cannot have changed, numbered,
/// and what each file imports of them and of the primitive constants (#419).
///
/// A `const` binds its object for good, so with no write rooted at the name
/// or an import of it and no object of the literal escaping as a value
/// ([`ModuleTable::const_exposures`]), every read through the binding, in
/// any file, sees what the literal holds: its members as written. Any other
/// object constant is demoted to [`ModuleConstInit::Ref`], the reading
/// before. A primitive constant cannot change. An import of either, through
/// any barrel, binds the same constant in the importing file. Each object
/// of a kept literal is numbered once, in [`ComponentId::MODULE`]'s range
/// above its anchors, so every analysis holds the same cells.
///
/// [`ComponentId::MODULE`]: crate::ir::ComponentId::MODULE
fn resolve_module_objects(
    table: &ModuleTable,
    mut consts: HashMap<PathBuf, HashMap<String, ModuleConstInit>>,
    callable: &dyn Fn(&std::path::Path, &str) -> bool,
) -> HashMap<PathBuf, HashMap<String, ModuleConstInit>> {
    use crate::ir::ConstTree;
    let trees: HashMap<(PathBuf, String), Arc<ConstTree>> = consts
        .iter()
        .flat_map(|(file, m)| {
            m.iter().filter_map(move |(name, init)| match init {
                ModuleConstInit::Object(t) => Some(((file.clone(), name.clone()), Arc::clone(t))),
                _ => None,
            })
        })
        .collect();
    let exposed = table.const_exposures(&trees, callable);
    let mut keys: Vec<&(PathBuf, String)> = trees.keys().collect();
    keys.sort();
    let mut next = crate::ir::ComponentId::MODULE.site_base() + (1 << 31);
    fn number(tree: &ConstTree, next: &mut u64) -> ConstTree {
        match tree {
            ConstTree::Object { members, .. } => {
                let id = crate::ir::types::ExprId(*next);
                *next += 1;
                let members = members
                    .iter()
                    .map(|(k, m)| (k.clone(), number(m, next)))
                    .collect();
                ConstTree::Object {
                    id,
                    members: Arc::new(members),
                }
            }
            other => other.clone(),
        }
    }
    for (file, name) in keys {
        let init = match exposed.contains(&(file.clone(), name.clone())) {
            true => ModuleConstInit::Ref,
            false => ModuleConstInit::Object(Arc::new(number(
                &trees[&(file.clone(), name.clone())],
                &mut next,
            ))),
        };
        if let Some(m) = consts.get_mut(file) {
            m.insert(name.clone(), init);
        }
    }
    // What each file imports of them.
    let graph = table.re_export_graph();
    let declares = |file: &std::path::Path, name: &str| {
        table
            .facts(file)
            .is_some_and(|f| f.bindings.iter().any(|b| b == name))
    };
    let mut extra: Vec<(PathBuf, String, ModuleConstInit)> = Vec::new();
    for file in table.paths() {
        let Some(facts) = table.facts(file) else {
            continue;
        };
        for (local, origin, exported) in &facts.imported {
            let Some((of, on)) = graph.origin(origin, exported, &declares) else {
                continue;
            };
            if let Some(init @ (ModuleConstInit::Object(_) | ModuleConstInit::Prim(_))) =
                consts.get(&of).and_then(|m| m.get(&on))
            {
                extra.push((file.clone(), local.clone(), init.clone()));
            }
        }
    }
    for (file, local, init) in extra {
        if let Some(m) = consts.get_mut(&file) {
            m.entry(local).or_insert(init);
        }
    }
    consts
}

/// Mark a context imported from another analyzed file as a context *here*,
/// and keep every file's table ([`LoweredProgram::module_consts`]).
///
/// `collect_module_consts` sees one file, so `import { Ctx } from "./ctx"` left
/// `Ctx` unproven and every `<Ctx.Provider>` unreachable to the provider
/// relation. Resolution has to happen once all files are lowered, which is
/// here; the enriched table of a file is the one every component of that
/// file shares, so the role stays in the single table its consumers already
/// read, and the one a body of that file inlined elsewhere reads (#354).
///
/// Through any barrel, as a module object constant's import is (#30): the
/// context is the cell of the file that declares it.
fn resolve_imported_contexts(
    lowered: &mut LoweredProgram,
    mut consts: HashMap<PathBuf, HashMap<String, ModuleConstInit>>,
    file_imports: &[(PathBuf, HashMap<String, ResolvedImport>)],
) {
    // `local name → the origin cell it names`. The origin is exactly what the
    // match above already established, and dropping it was #109's defect.
    let table = &lowered.module_table;
    let graph = table.re_export_graph();
    let declares = |file: &Path, name: &str| {
        table
            .facts(file)
            .is_some_and(|f| f.bindings.iter().any(|b| b == name))
    };
    let mut extra: Vec<(PathBuf, String, crate::ir::ContextId)> = Vec::new();
    for (file, imports) in file_imports {
        for (local, origin) in imports {
            let Some((of, on)) = graph.origin(&origin.file, &origin.imported, &declares) else {
                continue;
            };
            if let Some(ModuleConstInit::Context(id)) = consts.get(&of).and_then(|m| m.get(&on)) {
                extra.push((file.clone(), local.clone(), id.clone()));
            }
        }
    }
    for (file, name, id) in extra {
        if let Some(m) = consts.get_mut(&file) {
            m.insert(name, ModuleConstInit::Context(id));
        }
    }
    lowered.module_consts = consts
        .into_iter()
        .map(|(file, m)| (file, Arc::new(m)))
        .collect();
    for comp in &mut lowered.components {
        if let Some(map) = lowered.module_consts.get(&comp.file) {
            comp.module_consts = Arc::clone(map);
        }
    }
}

/// Run the inter-component analysis on an already-lowered program.
///
/// `config` is consumed: `function_registry` is filled from
/// [`LoweredProgram::utilities`] (any previously set value is overwritten).
/// The caller's `widen_threshold`, `summary_registry`, and `max_inline_depth`
/// are preserved.
pub fn analyze_lowered(
    lowered: LoweredProgram,
    strategy: RootStrategy,
    mut config: Config,
) -> ProgramAnalysisResult {
    config.function_registry =
        FunctionRegistry::from_functions_and_imports(lowered.utilities, lowered.utility_imports);
    config.class_registry =
        FunctionRegistry::from_functions_and_imports(lowered.classes, lowered.class_imports);
    let re_exports = lowered.module_table.re_export_graph();
    let registry = ComponentRegistry::from_components(lowered.components)
        .with_re_exports(re_exports.clone())
        .with_package_aliases(lowered.module_table.package_aliases());
    let hook_registry = HookRegistry::from_hooks(lowered.hooks).with_re_exports(re_exports);
    let foreign = &config.assumptions.foreign_realm_files;
    let accessors = lowered.module_table.accessor_names(&|file| {
        crate::project::glob::path_matches_any(foreign, &config.project_root, file)
    });
    let modules = crate::engine::ModuleScope::of(&lowered.module_table)
        .with_consts(lowered.module_consts)
        .with_contexts(lowered.contexts);
    let mut result = analyze_program_defining(
        registry,
        hook_registry,
        strategy,
        &config,
        accessors,
        modules,
    );
    result.file_table = lowered.file_table;
    result.module_table = lowered.module_table;
    result
}

/// Parse, lower, and analyze an explicit list of files.
///
/// Parse errors are reported on stderr; the file is skipped only when the
/// parser could not recover (same contract as [`analyze_with_resolvers`]).
/// Returns the analysis result and the number of files actually analysed.
pub fn analyze_files(
    files: &[PathBuf],
    resolver: &dyn ImportResolver,
    strategy: RootStrategy,
    config: Config,
) -> (ProgramAnalysisResult, usize) {
    let lowered = lower_files(files, resolver);
    for e in &lowered.parse_errors {
        if e.analyzed {
            eprintln!("[parse error] {}: {}", e.file.display(), e.message);
        } else {
            eprintln!(
                "[skipped] {}: {}, the file was not analyzed",
                e.file.display(),
                e.message
            );
        }
    }
    let file_count = lowered.file_count;
    (analyze_lowered(lowered, strategy, config), file_count)
}

/// Run the full reactant pipeline (discover → parse → lower → analyse) with
/// caller-provided `FileDiscoverer` and `ImportResolver` implementations.
///
/// Use this when integrating reactant programmatically e.g. a Next.js or
/// monorepo plugin that needs custom discovery (`app/**/page.tsx` only) or
/// custom import resolution (`tsconfig` path aliases).
///
/// `config` is consumed: the function fills in `function_registry` from the
/// utilities it lowers during this run (any previously set value is
/// overwritten). The caller's `widen_threshold`, `summary_registry`, and
/// `max_inline_depth` are preserved.
///
/// Returns the analysis result and the number of files actually analysed
/// (parse errors are reported on stderr and the file is skipped).
pub fn analyze_with_resolvers(
    root: &Path,
    discoverer: &dyn FileDiscoverer,
    resolver: &dyn ImportResolver,
    strategy: RootStrategy,
    config: Config,
) -> (ProgramAnalysisResult, usize) {
    let files = discoverer.discover(root);
    analyze_files(&files, resolver, strategy, config)
}

/// Source extensions of the default discovery. `pub`: the WASM host's
/// superset walk reads them at runtime (`host_constants`), so wrapper and
/// core cannot drift (ADR-022 §6).
pub const SOURCE_EXTENSIONS: &[&str] = &["ts", "tsx", "js", "jsx"];

/// Never walked, under every policy: `node_modules` nests by design and holds
/// no project source, and `.git` holds no source at all. Not overridable —
/// `--exclude-dir` narrows what else is skipped, it does not widen the walk
/// into a package tree.
pub const ALWAYS_EXCLUDED_DIRS: &[&str] = &["node_modules", ".git"];

/// The fallback exclusions, matched by bare name at any depth — used only for
/// a tree no `.gitignore` governs and no `--exclude-dir` describes.
///
/// Matching a bare name at any depth is what made this a soundness bug
/// (#137): it also drops build *tooling source* (`scripts/build/`) and any
/// feature directory that happens to be called `dist`. A repository states
/// which of its directories are generated, in the file git reads, so
/// [`gitignore`] is consulted first and these names are only the answer when
/// there is nothing to read.
pub const EXCLUDED_DIRS: &[&str] = &["node_modules", "dist", "build", ".next"];

/// What the WASM host's superset walk may prune without ever hiding a file
/// the engine would have read: [`ALWAYS_EXCLUDED_DIRS`] plus `.next`, a build
/// cache every Next.js `.gitignore` declares and whose contents would cost
/// the host hundreds of megabytes to load for nothing. Everything else the
/// host loads and the engine re-filters (ADR-022 §6).
pub const HOST_PRUNED_DIRS: &[&str] = &["node_modules", ".git", ".next"];

fn is_source_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };

    // *.d.ts (declaration files)
    if name.ends_with(".d.ts") {
        return false;
    }

    // *.test.* / *.spec.*
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    if let Some((_, suffix)) = stem.rsplit_once('.')
        && (suffix == "test" || suffix == "spec")
    {
        return false;
    }

    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => SOURCE_EXTENSIONS.contains(&ext),
        None => false,
    }
}

/// Whether the walk descends into `path`, whose bare name is `name`.
///
/// One precedence order, three sources (#137): the list the user configured,
/// else the repository's own `.gitignore`s, else the built-in names — with
/// [`ALWAYS_EXCLUDED_DIRS`] short-circuiting all three.
fn skip_dir(name: &str, path: &Path, configured: &[String], ignores: &GitignoreStack) -> bool {
    if ALWAYS_EXCLUDED_DIRS.contains(&name) {
        return true;
    }
    if !configured.is_empty() {
        return configured.iter().any(|c| c == name);
    }
    if !ignores.is_empty() {
        return ignores.ignores_dir(path);
    }
    EXCLUDED_DIRS.contains(&name)
}

fn walk(
    fs: &dyn FileSystem,
    dir: &Path,
    configured: &[String],
    ignores: &mut GitignoreStack,
    out: &mut Vec<PathBuf>,
    is_marker: &dyn Fn(&str) -> bool,
    marked: &mut Vec<PathBuf>,
) {
    let pushed = ignores.push_for(fs, dir);
    let mut dir_marked = false;
    for path in fs.read_dir(dir) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fs.is_dir(&path) {
            if skip_dir(name, &path, configured, ignores) {
                continue;
            }
            walk(fs, &path, configured, ignores, out, is_marker, marked);
        } else if fs.is_file(&path) {
            if !dir_marked && is_marker(name) {
                dir_marked = true;
                marked.push(dir.to_path_buf());
            }
            if is_source_file(&path) {
                out.push(path);
            }
        }
    }
    if pushed {
        ignores.pop();
    }
}

impl DefaultFileDiscoverer {
    /// [`FileDiscoverer::discover`], also returning every walked directory
    /// holding a file whose bare name satisfies `is_marker`, collected in the
    /// same pass: a caller that needs the tree's project roots does not walk
    /// it twice.
    pub fn discover_marked(
        &self,
        root: &Path,
        is_marker: &dyn Fn(&str) -> bool,
    ) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut files = Vec::new();
        let mut marked = Vec::new();
        if self.fs.is_file(root) {
            if is_source_file(root) {
                files.push(root.to_path_buf());
            }
            return (files, marked);
        }
        // The `.gitignore`s above `root` govern it too — `reactant check
        // src/features` is still inside the repository that wrote them.
        let mut ignores = GitignoreStack::seed(self.fs.as_ref(), root);
        walk(
            self.fs.as_ref(),
            root,
            &self.exclude_dirs,
            &mut ignores,
            &mut files,
            is_marker,
            &mut marked,
        );
        files.sort();
        marked.sort();
        (files, marked)
    }
}

impl FileDiscoverer for DefaultFileDiscoverer {
    fn discover(&self, root: &Path) -> Vec<PathBuf> {
        self.discover_marked(root, &|_| false).0
    }
}

/// Collapse `.` and `..` lexically, without touching the filesystem.
/// We don't use `fs::canonicalize` because it resolves symlinks (and on
/// Windows produces UNC paths), which is more than we need for registry keys.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                // Pop the last normal segment if any; otherwise keep `..`
                // (relative paths like `../foo` are valid).
                let popped = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if popped {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The source file a module path names, the way TypeScript's bundler
/// resolution reads it: a JavaScript extension swapped for TypeScript
/// (`./x.js` written for `./x.ts`), else the path itself when it is a source
/// file (never a `.d.ts`), else `<path>.<ext>`, else `<path>/index.<ext>`.
///
/// The one probe every resolver goes through. Only a JavaScript extension is
/// ever replaced: any other dot is part of the name, so `./Modal.context`
/// names `Modal.context.ts` and never `Modal.tsx` — swapping it bound the
/// wrong module, and analysed the wrong body.
pub(crate) fn probe_module(fs: &dyn FileSystem, path: &Path) -> Option<PathBuf> {
    let base = normalize(path);
    let is_source = |p: &PathBuf| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| SOURCE_EXTENSIONS.contains(&e))
            && !p.to_string_lossy().ends_with(".d.ts")
    };
    let javascript = base
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "js" | "jsx" | "mjs" | "cjs"));
    let swapped = ["ts", "tsx"]
        .iter()
        .filter(|_| javascript)
        .map(|ext| base.with_extension(ext));
    let appended = SOURCE_EXTENSIONS.iter().map(|ext| {
        let mut p = base.clone().into_os_string();
        p.push(format!(".{ext}"));
        PathBuf::from(p)
    });
    let index = SOURCE_EXTENSIONS
        .iter()
        .map(|ext| base.join(format!("index.{ext}")));
    swapped
        .chain(std::iter::once(base.clone()))
        .chain(appended)
        .chain(index)
        .find(|candidate| is_source(candidate) && fs.is_file(candidate))
}

impl ImportResolver for DefaultImportResolver {
    fn resolve(&self, from: &Path, specifier: &str) -> Option<PathBuf> {
        if !specifier.starts_with('.') {
            return None;
        }
        probe_module(self.fs.as_ref(), &from.parent()?.join(specifier))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    /// Lightweight scratch directory under the system temp dir.
    /// Cleans up on drop; unique per test via a process-local counter.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(label: &str) -> Self {
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "reactant-resolver-{}-{}-{}",
                std::process::id(),
                label,
                id,
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create tmp dir");
            Tmp(path)
        }

        fn write(&self, rel: &str, body: &str) -> PathBuf {
            let path = self.0.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parents");
            }
            fs::write(&path, body).expect("write file");
            path
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn rel(root: &Path, files: &[PathBuf]) -> Vec<String> {
        let mut names: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn discover_finds_tsx_files() {
        let tmp = Tmp::new("finds-tsx");
        tmp.write("Page.tsx", "");
        tmp.write("helper.ts", "");
        tmp.write("button.jsx", "");
        tmp.write("legacy.js", "");
        tmp.write("README.md", "");

        let files = DefaultFileDiscoverer::default().discover(tmp.path());
        let names = rel(tmp.path(), &files);
        assert_eq!(
            names,
            vec!["Page.tsx", "button.jsx", "helper.ts", "legacy.js"]
        );
    }

    #[test]
    fn discover_recurses_subdirectories() {
        let tmp = Tmp::new("recurse");
        tmp.write("app/page.tsx", "");
        tmp.write("app/components/Button.tsx", "");
        tmp.write("lib/utils/format.ts", "");

        let files = DefaultFileDiscoverer::default().discover(tmp.path());
        let names = rel(tmp.path(), &files);
        assert_eq!(
            names,
            vec![
                "app/components/Button.tsx",
                "app/page.tsx",
                "lib/utils/format.ts",
            ]
        );
    }

    #[test]
    fn discover_excludes_node_modules() {
        let tmp = Tmp::new("node-modules");
        tmp.write("Page.tsx", "");
        tmp.write("node_modules/react/index.tsx", "");
        tmp.write("node_modules/nested/lib/foo.ts", "");

        let files = DefaultFileDiscoverer::default().discover(tmp.path());
        let names = rel(tmp.path(), &files);
        assert_eq!(names, vec!["Page.tsx"]);
    }

    #[test]
    fn discover_excludes_build_dirs() {
        let tmp = Tmp::new("build-dirs");
        tmp.write("src/Page.tsx", "");
        tmp.write("dist/Page.tsx", "");
        tmp.write("build/Page.tsx", "");
        tmp.write(".next/Page.tsx", "");

        let files = DefaultFileDiscoverer::default().discover(tmp.path());
        let names = rel(tmp.path(), &files);
        assert_eq!(names, vec!["src/Page.tsx"]);
    }

    #[test]
    fn discover_excludes_test_and_declaration_files() {
        let tmp = Tmp::new("tests");
        tmp.write("Page.tsx", "");
        tmp.write("Page.test.tsx", "");
        tmp.write("Page.spec.ts", "");
        tmp.write("types.d.ts", "");

        let files = DefaultFileDiscoverer::default().discover(tmp.path());
        let names = rel(tmp.path(), &files);
        assert_eq!(names, vec!["Page.tsx"]);
    }

    #[test]
    fn discover_accepts_single_file() {
        let tmp = Tmp::new("single-file");
        let file = tmp.write("Page.tsx", "");

        let files = DefaultFileDiscoverer::default().discover(&file);
        assert_eq!(files, vec![file]);
    }

    #[test]
    fn discover_returns_empty_for_unknown_root() {
        let tmp = Tmp::new("missing");
        let missing = tmp.path().join("does-not-exist");

        let files = DefaultFileDiscoverer::default().discover(&missing);
        assert!(files.is_empty());
    }

    #[test]
    fn resolve_relative_ts() {
        let tmp = Tmp::new("resolve-ts");
        let from = tmp.write("a/b.tsx", "");
        let utils = tmp.write("a/utils.ts", "");

        let resolved = DefaultImportResolver::default().resolve(&from, "./utils");
        assert_eq!(resolved, Some(utils));
    }

    #[test]
    fn resolve_prefers_ts_over_js() {
        let tmp = Tmp::new("resolve-precedence");
        let from = tmp.write("a/b.tsx", "");
        let ts = tmp.write("a/utils.ts", "");
        tmp.write("a/utils.js", "");

        let resolved = DefaultImportResolver::default().resolve(&from, "./utils");
        assert_eq!(resolved, Some(ts));
    }

    /// A dot inside a module name is part of the name: `./Modal.context`
    /// is `Modal.context.ts`, and never the `Modal.tsx` beside it.
    #[test]
    fn resolve_keeps_a_dotted_name_whole() {
        let tmp = Tmp::new("resolve-dotted");
        let from = tmp.write("a/b.tsx", "");
        tmp.write("a/Modal.tsx", "");
        let context = tmp.write("a/Modal.context.ts", "");
        let r = DefaultImportResolver::default();
        assert_eq!(r.resolve(&from, "./Modal.context"), Some(context));
        assert_eq!(
            r.resolve(&from, "./Modal.styles"),
            None,
            "no `Modal.styles.*`: unresolved, not `Modal.tsx`"
        );
        let dir = tmp.write("a/Store.state/index.ts", "");
        assert_eq!(r.resolve(&from, "./Store.state"), Some(dir));
    }

    /// `./utils.js` written for `./utils.ts` (TypeScript's ESM convention)
    /// is the only extension ever replaced.
    #[test]
    fn resolve_maps_a_javascript_extension_to_typescript() {
        let tmp = Tmp::new("resolve-js-ext");
        let from = tmp.write("a/b.tsx", "");
        let ts = tmp.write("a/utils.ts", "");
        tmp.write("a/utils.js", "");
        let r = DefaultImportResolver::default();
        assert_eq!(r.resolve(&from, "./utils.js"), Some(ts.clone()));
        assert_eq!(r.resolve(&from, "./utils.ts"), Some(ts));
    }

    #[test]
    fn resolve_index_fallback() {
        let tmp = Tmp::new("resolve-index");
        let from = tmp.write("a/b.tsx", "");
        let index = tmp.write("a/utils/index.ts", "");

        let resolved = DefaultImportResolver::default().resolve(&from, "./utils");
        assert_eq!(resolved, Some(index));
    }

    #[test]
    fn resolve_parent_directory() {
        let tmp = Tmp::new("resolve-parent");
        let from = tmp.write("a/b/c.tsx", "");
        let sibling = tmp.write("a/sibling.tsx", "");

        let resolved = DefaultImportResolver::default().resolve(&from, "../sibling");
        assert_eq!(resolved, Some(sibling));
    }

    #[test]
    fn resolve_package_returns_none() {
        let tmp = Tmp::new("resolve-package");
        let from = tmp.write("a/b.tsx", "");

        assert!(
            DefaultImportResolver::default()
                .resolve(&from, "@tanstack/react-query")
                .is_none()
        );
        assert!(
            DefaultImportResolver::default()
                .resolve(&from, "react")
                .is_none()
        );
    }

    /// A syntax error the parser recovered from must not cost us the file.
    /// oxc keeps moving TS semantic checks into the parser, so keying the
    /// skip on "any diagnostic" silently drops more and more real files —
    /// a forbidden false negative. Only `panicked` means "nothing to lower".
    #[test]
    fn recovered_syntax_error_still_lowers_the_file() {
        let tmp = Tmp::new("recovered-parse");
        let file = tmp.write(
            "App.tsx",
            r#"
import { useState, useEffect } from "react";

const z = a ?? b || c;

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => { setN(n + 1); });
  return <div>{n}</div>;
}
"#,
        );

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert_eq!(lowered.file_count, 1, "the file must still be analysed");
        assert!(
            lowered.components.iter().any(|c| c.name == "App"),
            "the component must be lowered from the recovered AST"
        );
        assert_eq!(
            lowered.parse_errors.len(),
            1,
            "the diagnostic is still reported, it just no longer skips"
        );
        assert_eq!(lowered.parse_errors[0].file, file);
        assert!(
            lowered.parse_errors[0].analyzed,
            "a recovered error must not read as a dropped file"
        );
    }

    /// The other side of the contract: when the parser panics the program is
    /// empty, so the file is skipped and recorded.
    #[test]
    fn unrecoverable_parse_error_skips_the_file() {
        let tmp = Tmp::new("panicked-parse");
        let file = tmp.write(
            "Broken.tsx",
            "const = ;\nexport function App() { return <div />; }\n",
        );

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert_eq!(lowered.file_count, 0);
        assert!(lowered.components.is_empty());
        assert_eq!(lowered.parse_errors.len(), 1);
        assert_eq!(lowered.parse_errors[0].file, file);
        assert!(
            !lowered.parse_errors[0].analyzed,
            "a dropped file must say so, its findings are missing, not absent"
        );
    }

    /// JSX in a `.js` file is the Babel/CRA/Docusaurus convention. Parsing
    /// `.js` as a CommonJS script made the parser panic on the first JSX
    /// element, dropping the whole file — three real excalidraw components were
    /// lost that way.
    #[test]
    fn jsx_in_a_dot_js_file_is_analyzed() {
        let tmp = Tmp::new("jsx-in-js");
        let file = tmp.write(
            "Loop.js",
            "import { useState } from 'react';\n\
             export function Loop() {\n\
               const [n, setN] = useState(0);\n\
               setN(n + 1);\n\
               return <div>{n}</div>;\n\
             }\n",
        );

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert!(
            lowered.parse_errors.is_empty(),
            "JSX in `.js` must parse cleanly: {:?}",
            lowered.parse_errors
        );
        assert_eq!(lowered.file_count, 1);
        assert!(
            lowered.components.iter().any(|c| c.name == "Loop"),
            "the component must be lowered, got {:?}",
            lowered
                .components
                .iter()
                .map(|c| &c.name)
                .collect::<Vec<_>>()
        );
    }

    /// `import.meta` is legal in a `.js` module and appears in real config
    /// files (three chakra-ui `eslint.config.js`). Script mode rejected it.
    #[test]
    fn import_meta_in_a_dot_js_file_parses() {
        let tmp = Tmp::new("import-meta-js");
        let file = tmp.write(
            "eslint.config.js",
            "const dir = import.meta.url;\nexport default [dir];\n",
        );

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert!(
            lowered.parse_errors.is_empty(),
            "`import.meta` in `.js` must parse cleanly: {:?}",
            lowered.parse_errors
        );
    }

    /// The other half of `.js`: a CommonJS script must keep parsing. The module
    /// kind is unambiguous, so `require`/`module.exports` and `import.meta` are
    /// both fine in the same extension.
    #[test]
    fn commonjs_in_a_dot_js_file_still_parses() {
        let tmp = Tmp::new("cjs-in-js");
        let file = tmp.write(
            "util.js",
            "const path = require('path');\nmodule.exports = { path };\n",
        );

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert!(
            lowered.parse_errors.is_empty(),
            "a CommonJS `.js` must parse cleanly: {:?}",
            lowered.parse_errors
        );
    }

    /// `.ts` is the extension that cannot share the JSX flag: `<T>expr` is a
    /// type assertion there, and a JSX element in `.tsx`.
    #[test]
    fn ts_keeps_angle_bracket_type_assertions() {
        let tmp = Tmp::new("ts-assertion");
        let file = tmp.write("cast.ts", "const n = <number>maybe;\nexport default n;\n");

        let lowered = lower_files(
            std::slice::from_ref(&file),
            &DefaultImportResolver::default(),
        );

        assert!(
            lowered.parse_errors.is_empty(),
            "`<number>x` must stay a type assertion in `.ts`: {:?}",
            lowered.parse_errors
        );
    }

    #[test]
    fn resolve_missing_returns_none() {
        let tmp = Tmp::new("resolve-missing");
        let from = tmp.write("a/b.tsx", "");

        assert!(
            DefaultImportResolver::default()
                .resolve(&from, "./nope")
                .is_none()
        );
    }

    // ── Combinators ───────────────────────────────────────────────────────────

    /// Answers `specifier` with a fixed path, and nothing else.
    struct Fixed(&'static str, PathBuf);

    impl ImportResolver for Fixed {
        fn resolve(&self, _from: &Path, specifier: &str) -> Option<PathBuf> {
            (specifier == self.0).then(|| self.1.clone())
        }
    }

    #[test]
    fn chain_takes_the_first_resolver_that_answers() {
        let chain = ChainResolver::new(vec![
            Box::new(Fixed("@ui", PathBuf::from("/first.tsx"))),
            Box::new(Fixed("@ui", PathBuf::from("/second.tsx"))),
            Box::new(Fixed("@app", PathBuf::from("/app.tsx"))),
        ]);
        let from = Path::new("/x/y.tsx");

        assert_eq!(
            chain.resolve(from, "@ui"),
            Some(PathBuf::from("/first.tsx")),
            "earlier resolvers win"
        );
        assert_eq!(
            chain.resolve(from, "@app"),
            Some(PathBuf::from("/app.tsx")),
            "later resolvers still get their turn"
        );
        assert_eq!(chain.resolve(from, "@nope"), None);
    }

    #[test]
    fn empty_chain_resolves_nothing() {
        assert!(
            ChainResolver::new(vec![])
                .resolve(Path::new("/x/y.tsx"), "@ui")
                .is_none()
        );
    }

    /// The point of #59: two files in the same run resolving one specifier to
    /// two different places, which a single per-run resolver cannot express.
    #[test]
    fn scoped_routes_by_the_importing_file() {
        let resolver = ScopedResolver::new(Box::new(Fixed("@x", PathBuf::from("/root.tsx"))))
            .scope(
                "/repo/packages/ui",
                Box::new(Fixed("@x", PathBuf::from("/ui.tsx"))),
            )
            .scope(
                "/repo/apps/web",
                Box::new(Fixed("@x", PathBuf::from("/web.tsx"))),
            );

        assert_eq!(
            resolver.resolve(Path::new("/repo/packages/ui/Button.tsx"), "@x"),
            Some(PathBuf::from("/ui.tsx"))
        );
        assert_eq!(
            resolver.resolve(Path::new("/repo/apps/web/Page.tsx"), "@x"),
            Some(PathBuf::from("/web.tsx"))
        );
        assert_eq!(
            resolver.resolve(Path::new("/elsewhere/Other.tsx"), "@x"),
            Some(PathBuf::from("/root.tsx")),
            "a file under no scope falls back"
        );
    }

    /// A nested scope overrides the one that contains it — longest prefix wins,
    /// the same rule tsconfig `paths` follows.
    #[test]
    fn the_innermost_scope_wins() {
        let resolver = ScopedResolver::new(Box::new(Fixed("@x", PathBuf::from("/root.tsx"))))
            .scope("/repo", Box::new(Fixed("@x", PathBuf::from("/outer.tsx"))))
            .scope(
                "/repo/packages/ui",
                Box::new(Fixed("@x", PathBuf::from("/inner.tsx"))),
            );

        assert_eq!(
            resolver.resolve(Path::new("/repo/packages/ui/Button.tsx"), "@x"),
            Some(PathBuf::from("/inner.tsx"))
        );
        assert_eq!(
            resolver.resolve(Path::new("/repo/other.tsx"), "@x"),
            Some(PathBuf::from("/outer.tsx"))
        );
    }

    /// #344: a hook bound to what another file's function returns is that
    /// function's closure, keyed by the binding's file, its body read in the
    /// factory's file; two bindings of one factory are two hooks.
    #[test]
    fn a_hook_value_s_factory_may_be_another_file_s() {
        let fs = Arc::new(MemFileSystem::from_map([
            (
                PathBuf::from("/p/App.tsx"),
                "import { make } from \"./make\";\n\
                 export const useA = make(1);\nexport const useB = make(2);"
                    .to_string(),
            ),
            (
                PathBuf::from("/p/make.tsx"),
                "import { useState } from \"react\";\n\
                 export function make(step) {\n  return () => useState(step);\n}"
                    .to_string(),
            ),
        ]));
        let files = [PathBuf::from("/p/App.tsx"), PathBuf::from("/p/make.tsx")];
        let resolver = DefaultImportResolver::new(fs.clone());
        let lowered = lower_files_with(fs.as_ref(), &files, &resolver);
        for name in ["useA", "useB"] {
            let hook = lowered
                .hooks
                .iter()
                .find(|h| h.name == name)
                .unwrap_or_else(|| panic!("{name} lowered"));
            assert_eq!(hook.file, Path::new("/p/App.tsx"));
            assert_eq!(hook.body_file(), Path::new("/p/make.tsx"));
            assert!(
                matches!(hook.hooks[..], [crate::ir::HookEntry::State { .. }]),
                "{:?}",
                hook.hooks
            );
        }
    }
}
