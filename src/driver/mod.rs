//! The shared frontend driver (ADR-022 §6): the whole `check` composition —
//! project context, discovery, lowering, analysis, rule pass, counting,
//! exit policy, rendering — behind one function used verbatim by the native
//! CLI and the WASM entry point, so their behavior cannot fork.
//!
//! The host owns everything OS-flavored: argv parsing, config discovery and
//! override resolution (done *before* calling in, on the registry),
//! tty/`NO_COLOR` sniffing (resolved into [`CheckOptions::color`]), stream
//! writing and the process exit. The driver only reads through the
//! [`FileSystem`] seam and returns buffered streams.

mod blind_spots;
mod human;
mod json;
mod locations;
pub mod palette;
mod report;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::assumptions::Assumptions;
use crate::engine::{ComponentRegistry, Config, RootStrategy, SymbolGraph};
use crate::project::{self, ProjectKind};
use crate::resolver::{DefaultFileDiscoverer, FileSystem, analyze_lowered, lower_files_with};
use crate::rules::{Diagnostic, ProgramCache, RuleRegistry, SafeCheck, Severity};

use crate::ir::{CompOrigin, ComponentId};
pub use blind_spots::BlindSpot;
pub use palette::Palette;
pub use report::{CheckReport, ComponentReport, Followed, Hidden};

pub const EXIT_OK: i32 = 0;
pub const EXIT_FINDINGS: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailOn {
    Error,
    Warning,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectOverride {
    Auto,
    Vite,
    NextJs,
    Plain,
}

/// Resolved `check` options — CLI flags and config values already merged by
/// the host (flags win, ADR-022 §5).
pub struct CheckOptions {
    pub info: bool,
    pub show_clean: bool,
    pub trace: bool,
    pub verbose: bool,
    pub all_roots: bool,
    pub entry: Vec<String>,
    /// Directory names never walked (`--exclude-dir`). Non-empty replaces the
    /// default policy; see [`crate::resolver::EXCLUDED_DIRS`].
    pub exclude_dirs: Vec<String>,
    /// `--follow-imports`: analyse the files the named ones import, instead of
    /// treating discovery as the sole producer of lowered files (#138). The
    /// report still covers only the components defined in the named paths.
    pub follow_imports: bool,
    /// The assumptions the run declares (config section and `--assume`
    /// merged, ADR-048): taken as true by the analysis, stated in the output.
    pub assumptions: Assumptions,
    pub format: ReportFormat,
    /// `--per-component`: one row per component a finding is reported
    /// through, instead of one row per finding (#271).
    pub per_component: bool,
    pub fail_on: FailOn,
    pub project: ProjectOverride,
    /// Resolved by the host (tty + NO_COLOR + --no-color); the driver never
    /// sniffs the environment.
    pub color: bool,
}

/// Buffered run result: the host writes the streams and exits.
pub struct CheckOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

impl CheckOutput {
    fn usage(stderr: String) -> Self {
        CheckOutput {
            stdout: String::new(),
            stderr,
            exit_code: EXIT_USAGE,
        }
    }
}

/// The full check pipeline. `registry` arrives ready (natives + packs +
/// overrides installed); `paths` are the positional arguments, replayed
/// identically by every host; `display` renders paths for output (the CLI
/// passes a cwd-relativizer, WASM the identity).
pub fn run_check(
    fs: Arc<dyn FileSystem>,
    paths: &[String],
    registry: &RuleRegistry,
    opts: &CheckOptions,
    display: &dyn Fn(&Path) -> String,
) -> CheckOutput {
    let mut err = String::new();
    let lowering = crate::profile::phase("lowering");

    // ── Mistyped command ──────────────────────────────────────────────────────
    // A first argument naming nothing on disk is a mistyped path when it looks
    // like one, and a mistyped command otherwise (`reactant chekc`), which the
    // command list answers better than an IO error. Only the first argument:
    // that is the only position a command can occupy.
    if let Some(first) = paths.first()
        && !first.contains(['/', '\\', '.'])
        && !fs.is_dir(Path::new(first))
        && !fs.is_file(Path::new(first))
    {
        let _ = writeln!(err, "[error] no command or path named `{first}`");
        let _ = writeln!(err);
        err.push_str(&run_help(opts.color));
        return CheckOutput::usage(err);
    }

    // ── Project context ───────────────────────────────────────────────────────
    // The first directory argument drives project detection; other paths are
    // discovered as-is, and each resolves through its own project's scope
    // (see `scope_by_project` below).
    let project_root = paths
        .iter()
        .map(Path::new)
        .find(|p| fs.is_dir(p))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let forced = match opts.project {
        ProjectOverride::Auto => None,
        ProjectOverride::Vite => Some(ProjectKind::Vite),
        ProjectOverride::NextJs => Some(ProjectKind::NextJs),
        ProjectOverride::Plain => Some(ProjectKind::Plain),
    };
    // Forcing a build-tool kind whose marker file is absent is honored (the
    // tsconfig aliases are usually still right) but said out loud. Uses the
    // same upward walk `build_context` does, so the warning cannot claim a
    // marker is missing that the resolver went on to find one level up.
    if let Some(kind @ (ProjectKind::Vite | ProjectKind::NextJs)) = forced
        && project::locate(&project_root, fs.as_ref()).map(|(k, _)| k) != Some(kind)
    {
        let (flag, marker) = match kind {
            ProjectKind::NextJs => ("next", "next.config.*"),
            _ => ("vite", "vite.config.*"),
        };
        let _ = writeln!(
            err,
            "[warn] --project {flag}: no {marker} found in {}, still trying tsconfig paths",
            project_root.display()
        );
    }
    let ctx = project::build_context(&project_root, forced, fs.clone());
    // Everything this run knows it did not read, gathered as it is discovered.
    // A non-empty list is what stops the summary claiming a clean bill.
    let mut blind: Vec<BlindSpot> = Vec::new();
    if let Some(warning) = &ctx.alias_warning {
        let _ = writeln!(err, "[warn] {warning}");
        blind.push(BlindSpot::unresolved_aliases(warning));
    }
    if opts.verbose && ctx.kind != ProjectKind::Plain {
        let _ = writeln!(
            err,
            "[verbose] {} project: discovery root {}, tsconfig aliases {}",
            match ctx.kind {
                ProjectKind::NextJs => "next.js",
                _ => "vite",
            },
            ctx.discovery_root.display(),
            if ctx.alias_warning.is_none() {
                "loaded"
            } else {
                "unavailable"
            }
        );
    }

    // ── Discovery ─────────────────────────────────────────────────────────────
    let discoverer =
        DefaultFileDiscoverer::new(fs.clone()).with_exclude_dirs(opts.exclude_dirs.clone());
    let mut files: Vec<PathBuf> = Vec::new();
    // Where each other directory argument starts, and every directory under
    // the walk holding a project marker: the candidate resolution scopes.
    let mut starts: Vec<PathBuf> = Vec::new();
    let mut marked: Vec<PathBuf> = Vec::new();
    for input in paths {
        let p = Path::new(input);
        if fs.is_dir(p) {
            // The project-root dir may be narrowed (vite/next → <root>/src).
            let walk_root = if *p == *project_root {
                &ctx.discovery_root
            } else {
                starts.push(p.to_path_buf());
                p
            };
            let (found, roots) = discoverer.discover_marked(walk_root, &project::is_root_marker);
            if found.is_empty() {
                let _ = writeln!(err, "[error] no .ts/.tsx/.js/.jsx files found in {input}");
                return CheckOutput::usage(err);
            }
            files.extend(found);
            marked.extend(roots);
        } else if fs.is_file(p) {
            files.push(p.to_path_buf());
        } else {
            let _ = writeln!(err, "[error] no such file or directory: {input}");
            return CheckOutput::usage(err);
        }
    }
    // Each file resolves its imports through the innermost project holding
    // it; the first argument's context serves the rest.
    let resolver = project::scope_by_project(ctx.resolver, &starts, &marked, fs.clone());

    // ── Follow import edges (#138, opt-in) ────────────────────────────────────
    // The paths the user named stay the report's scope; the closure only makes
    // their analysis correct. Computed before lowering so it costs one extra
    // parse per file rather than one whole extra lowering pass per depth level.
    let named: std::collections::HashSet<PathBuf> = files
        .iter()
        .map(|p| crate::resolver::normalize(p))
        .collect();
    let mut followed_files: Vec<PathBuf> = Vec::new();
    if opts.follow_imports {
        followed_files = crate::resolver::import_closure(fs.as_ref(), &files, resolver.as_ref());
        if opts.verbose {
            for path in &followed_files {
                let _ = writeln!(err, "[verbose] followed import: {}", display(path));
            }
        }
        files.extend(followed_files.iter().cloned());
    }

    // ── Lower ─────────────────────────────────────────────────────────────────
    let mut lowered = lower_files_with(fs.as_ref(), &files, resolver.as_ref());
    // A file the parser recovered from is noise, and stays on the human
    // channel. A *dropped* file is not: everything it held is a silent false
    // negative, so it is reported whatever the format — stderr is a separate
    // stream, so stdout stays exactly one JSON document.
    let mut dropped = 0usize;
    for e in &lowered.parse_errors {
        if e.analyzed {
            if opts.format == ReportFormat::Human {
                let _ = writeln!(err, "[parse error] {}: {}", e.file.display(), e.message);
            }
        } else {
            dropped += 1;
            let _ = writeln!(
                err,
                "[skipped] {}: {}, the file was not analyzed",
                e.file.display(),
                e.message
            );
        }
    }
    if dropped > 0 {
        blind.push(BlindSpot::unparsed_files(dropped));
    }

    // An import the resolver mapped to a real file that discovery never
    // reached: the pipeline knew where the code was and did not read it (#9).
    // Read off the resolved edges rather than re-resolving, so this cannot
    // disagree with what lowering actually did.
    let analysed: std::collections::HashSet<PathBuf> = files
        .iter()
        .map(|p| crate::resolver::normalize(p))
        .collect();
    let unread: std::collections::BTreeSet<&PathBuf> = lowered
        .module_table
        .paths()
        .filter_map(|p| lowered.module_table.facts(p))
        .flat_map(|f| f.imports.iter())
        .filter(|dep| !analysed.contains(*dep))
        .collect();
    if !unread.is_empty() {
        let examples: Vec<String> = unread.iter().take(3).map(|p| display(p)).collect();
        blind.push(BlindSpot::unread_imports(&examples, unread.len()));
    }

    let strategy = if !opts.entry.is_empty() {
        RootStrategy::Explicit(opts.entry.iter().map(|s| s.trim().to_string()).collect())
    } else if opts.all_roots {
        RootStrategy::AllComponents
    } else {
        RootStrategy::Heuristic
    };

    // `(file, name)` → (file, hook count), built before analysis consumes the
    // components. Keyed by the component's *origin*, which is what
    // `ComponentTable` resolves an id to — never by the display name, whose
    // spelling depends on which other files the run happened to include (#7).
    // The hook count is the lowered one, before custom-hook expansion.
    let temp_registry = ComponentRegistry::from_components(lowered.components.clone());
    let mut component_meta: HashMap<CompOrigin, (PathBuf, usize)> = HashMap::new();
    for c in &lowered.components {
        component_meta.insert(
            CompOrigin {
                file: c.file.clone(),
                name: c.name.clone(),
            },
            (c.file.clone(), c.hooks.len()),
        );
    }

    // An `--entry` name that matches nothing selects no root, which silently
    // collapses the run to intra-component analysis — every cross-component
    // finding lost to a typo, with an otherwise clean report. Fail instead.
    let unmatched = strategy.unmatched(&temp_registry);
    if !unmatched.is_empty() {
        for name in &unmatched {
            let _ = writeln!(err, "[error] --entry: no component named `{name}`");
        }
        let _ = writeln!(
            err,
            "[error] name a component defined in the analysed files, `Name@path` \
             to pick one of several with the same name"
        );
        return CheckOutput::usage(err);
    }
    drop(temp_registry);

    if opts.verbose {
        let symbol_graph = SymbolGraph::build(&lowered.components, &lowered.hooks);
        let topo = symbol_graph.topo_sort();
        let _ = writeln!(
            err,
            "[verbose] symbol graph: {} nodes, topo order = [{}]",
            topo.len(),
            topo.iter()
                .map(|n| format!("{}@{}", n.name, n.file.display()))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    if lowered.components.is_empty() {
        let report = CheckReport {
            components: vec![],
            files_analyzed: lowered.file_count,
            parse_errors: lowered.parse_errors,
            errors: 0,
            warnings: 0,
            infos: 0,
            hidden: Hidden::default(),
            exit_code: EXIT_OK,
            file_table: lowered.file_table,
            blind_spots: blind,
            assumptions: opts.assumptions.clone(),
            warn_unfollowed_hand_overs: registry.warns_unfollowed_hand_overs(),
            followed: opts.follow_imports.then(|| Followed {
                files: followed_files.len(),
                examples: followed_files.iter().take(3).map(|p| display(p)).collect(),
                withheld: 0,
                withheld_examples: Vec::new(),
            }),
        };
        return CheckOutput {
            stdout: render(&report, opts, display),
            stderr: err,
            exit_code: report.exit_code,
        };
    }

    // ── Analyze ───────────────────────────────────────────────────────────────
    let file_count = lowered.file_count;
    let parse_errors = std::mem::take(&mut lowered.parse_errors);
    // Ship with the common library-hook summaries (TanStack Query, React Router)
    // enabled: they resolve these hooks to ⊤ as *known* hooks, so a real
    // `useQuery`/`useNavigate` no longer emits `analysis-limit/unknown-hook`
    // noise. `Config::default()` stays empty so unit tests keep their baselines.
    let config = Config {
        summary_registry: crate::registry::SummaryRegistry::new_with_common(),
        assumptions: opts.assumptions.clone(),
        project_root: project_root.clone(),
        ..Config::default()
    };
    drop(lowering);
    let analysis = crate::profile::phase("analysis");
    let program_result = analyze_lowered(lowered, strategy, config);
    drop(analysis);
    let rules = crate::profile::phase("rules");

    if opts.verbose {
        let _ = writeln!(
            err,
            "[verbose] {} components analyzed",
            program_result.stats.components_analyzed
        );
        let _ = writeln!(
            err,
            "[verbose] cache hits: {}, misses: {}",
            program_result.stats.cache_hits, program_result.stats.cache_misses
        );
        // Why no hand-over is read as one to a package's code in this run
        // ([`crate::engine::Handover`]).
        let mut paths: Vec<&PathBuf> = program_result.module_table.paths().collect();
        paths.sort();
        let install = paths.into_iter().find_map(|p| {
            let i = program_result
                .module_table
                .facts(p)?
                .member_install
                .as_ref()?;
            Some((p, i))
        });
        let _ = match install {
            Some((p, i)) => writeln!(
                err,
                "[verbose] package members may be replaced: {}:{} `{}`",
                display(p),
                i.line,
                i.text
            ),
            None => writeln!(err, "[verbose] package members intact"),
        };
    }

    // ── Rules + filtering ─────────────────────────────────────────────────────
    // Rendered in display-name order: the report's own ordering, decided
    // where the names are minted rather than by the id interning order.
    let mut names: Vec<(String, ComponentId)> = program_result
        .components
        .keys()
        .map(|id| (program_result.display_name(*id), *id))
        .collect();
    names.sort();

    let mut components = Vec::new();
    let (mut errors, mut warnings, mut infos) = (0usize, 0usize, 0usize);
    // Findings in files reached by `--follow-imports`: counted and named, never
    // shown. The user asked about the paths they named, and widening the report
    // to a file they did not name is the surprise the flag exists to avoid.
    let mut withheld = 0usize;
    let mut withheld_files: std::collections::BTreeSet<String> = Default::default();
    // The Info rows of the reported components that `--info` would show.
    let mut hidden_rows: Vec<Diagnostic> = Vec::new();

    // One cache for the whole run: rules needing whole-program structure (the
    // churn graph of `infinite-loop`) build it once here instead of once per
    // component, which used to make the rules phase quadratic (issue #86).
    let rule_cache = ProgramCache::new(&program_result);

    for (name, id) in names {
        // What this component is called in the report, and what the analysis
        // knows it as: minted once here, never compared.
        let meta = program_result
            .component_table
            .origin(id)
            .and_then(|o| component_meta.get(o));
        if opts.verbose {
            let result = &program_result.components[&id];
            let mut labels: Vec<_> = result.widen_trace.keys().copied().collect();
            labels.sort_unstable();
            let _ = writeln!(
                err,
                "  [verbose] {name}: {} iteration(s), widened: {labels:?}",
                result.iterations
            );
        }

        // The whole rule pass (check + safe_check fallback + severity clamp +
        // off/allow filters + deterministic sort) lives in the registry —
        // shared with every other frontend. Only the `--info` visibility
        // filter is a display concern kept here.
        let findings = registry.check_component(&rule_cache, id);
        let safe_checks: Vec<SafeCheck> = findings.safe_checks;
        let suspended_safe_checks = findings.suspended_safe_checks;
        // Without `--info` the Info rows are counted, not shown.
        let (diags, hidden_here): (Vec<Diagnostic>, Vec<Diagnostic>) = findings
            .diagnostics
            .into_iter()
            .partition(|d| d.severity() != Severity::Info || opts.info);

        // A component defined outside the named paths exists in this run only
        // to make the named ones analysable. Its findings are real, and saying
        // how many there are is the honest half of not showing them.
        if let Some((file, _)) = meta
            && !named.contains(&crate::resolver::normalize(file))
        {
            if !diags.is_empty() {
                withheld += diags.len();
                withheld_files.insert(display(file));
            }
            continue;
        }
        let hidden_infos = hidden_here.len();
        hidden_rows.extend(hidden_here);

        errors += diags
            .iter()
            .filter(|d| d.severity() == Severity::Error)
            .count();
        warnings += diags
            .iter()
            .filter(|d| d.severity() == Severity::Warning)
            .count();
        infos += diags
            .iter()
            .filter(|d| d.severity() == Severity::Info)
            .count();

        let (file, hook_count) = meta
            .map(|(f, h)| (Some(f.clone()), *h))
            .unwrap_or((None, 0));

        components.push(ComponentReport {
            name,
            file,
            hook_count,
            diagnostics: diags,
            safe_checks,
            suspended_safe_checks,
            hidden_infos,
        });
    }

    drop(rules);
    crate::profile::report();
    let exit_code = match opts.fail_on {
        FailOn::Error if errors > 0 => EXIT_FINDINGS,
        FailOn::Warning if errors + warnings > 0 => EXIT_FINDINGS,
        _ => EXIT_OK,
    };

    let report = CheckReport {
        components,
        files_analyzed: file_count,
        parse_errors,
        errors,
        warnings,
        infos,
        hidden: locations::hidden(&hidden_rows, opts.per_component),
        exit_code,
        file_table: program_result.file_table,
        blind_spots: blind,
        assumptions: opts.assumptions.clone(),
        warn_unfollowed_hand_overs: registry.warns_unfollowed_hand_overs(),
        followed: opts.follow_imports.then(|| Followed {
            files: followed_files.len(),
            examples: followed_files.iter().take(3).map(|p| display(p)).collect(),
            withheld,
            withheld_examples: withheld_files.iter().take(3).cloned().collect(),
        }),
    };
    CheckOutput {
        stdout: render(&report, opts, display),
        stderr: err,
        exit_code: report.exit_code,
    }
}

fn render(report: &CheckReport, opts: &CheckOptions, display: &dyn Fn(&Path) -> String) -> String {
    // One grouping for both renderers (#271), so the two formats cannot
    // disagree about which rows a finding is.
    let locations = locations::LocationIndex::build(&report.components, opts.per_component);
    match opts.format {
        ReportFormat::Human => human::render(
            report,
            opts.color,
            opts.show_clean,
            opts.info,
            opts.trace,
            &locations,
            display,
        ),
        ReportFormat::Json => json::render(report, &locations, display),
    }
}

/// The help page: the command listing both frontends print, for `reactant
/// help`, for `npx reactant-analyzer --help`, and for a first argument that
/// names neither a command nor a path. It lives here, next to the other
/// renderers, so the native binary and the WASM wrapper cannot drift apart.
pub fn run_help(color: bool) -> String {
    const USAGE: &[(&str, &str)] = &[
        ("reactant", "analyze the current directory"),
        ("reactant <paths>...", "analyze these files and directories"),
        ("reactant <command> [args]", "run one of the commands below"),
    ];
    const COMMANDS: &[(&str, &str)] = &[
        (
            "check [paths]...",
            "analyze files or directories (the default command)",
        ),
        ("rules", "list every diagnostic the analyzer can emit"),
        (
            "explain <rule>",
            "document one diagnostic, with an example and a fix",
        ),
        (
            "schemas [--out <dir>]",
            "emit the JSON Schemas for packs and the config file",
        ),
        (
            "packs build <file>",
            "compile a JS rule pack to pack.json (npm package only)",
        ),
        ("help", "print this page"),
    ];
    const OPTIONS: &[(&str, &str)] = &[
        ("--info", "show Info diagnostics and the checks that passed"),
        (
            "--warn-unfollowed-hand-overs",
            "show setters handed to program code the analysis does not follow as warnings",
        ),
        ("--show-clean", "show components with no findings"),
        ("--trace", "show each finding's causal chain"),
        (
            "--verbose",
            "debug output (symbol graph, fixpoint stats) on stderr",
        ),
        ("--all-roots", "analyze every component as an entry point"),
        ("--entry <names>", "entry point components, comma-separated"),
        (
            "--exclude-dir <names>",
            "directory names to skip, at any depth",
        ),
        (
            "--follow-imports",
            "also analyze what the named paths import",
        ),
        (
            "--assume <name[=value]>",
            "take a statement about the program as true (repeatable)",
        ),
        ("--format <fmt>", "human or json (default: human)"),
        (
            "--fail-on <severity>",
            "error, warning or never (default: warning)",
        ),
        (
            "--project <kind>",
            "auto, vite, next or plain (default: auto)",
        ),
        ("--rule <name>", "only report this diagnostic (repeatable)"),
        (
            "--ignore-rule <name>",
            "suppress this diagnostic (repeatable)",
        ),
        (
            "--config <path>",
            "config file (default: <root>/reactant.config.json)",
        ),
        ("--no-color", "disable ANSI colors (also honored: NO_COLOR)"),
    ];

    let p = Palette::pick(color);
    let mut out = String::new();
    let section = |out: &mut String, title: &str, rows: &[(&str, &str)]| {
        let width = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0) + 3;
        let _ = writeln!(out);
        let _ = writeln!(out, "{}{title}{}", p.bold, p.reset);
        for (name, text) in rows {
            let _ = writeln!(out, "  {}{name:<width$}{}{text}", p.bold, p.reset);
        }
    };

    let _ = writeln!(
        out,
        "reactant: static analyzer for React hook bugs, based on abstract interpretation"
    );
    section(&mut out, "Usage:", USAGE);
    section(&mut out, "Commands:", COMMANDS);
    section(&mut out, "Options (check):", OPTIONS);
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Exit codes: 0 clean, 1 findings at or above --fail-on, 2 usage or IO error."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Run `reactant rules` for every diagnostic, `reactant explain <rule>` for one."
    );
    out
}

/// The `rules` listing: every diagnostic name with its summary, the ones off
/// by default marked.
pub fn run_rules_list(registry: &RuleRegistry, color: bool) -> String {
    let p = Palette::pick(color);
    let mut out = String::new();
    let width = registry.docs().map(|d| d.name.len()).max().unwrap_or(0);
    for doc in registry.docs() {
        let off = if crate::rules::docs::OFF_BY_DEFAULT.contains(&doc.name.as_ref()) {
            format!("  {}(off by default){}", p.dim, p.reset)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  {}{:width$}{}  {}{off}",
            p.bold, doc.name, p.reset, doc.summary
        );
    }
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Run `reactant explain <rule>` for details, example, and fix. A rule off by \
         default runs when the config names it (`\"<rule>\": \"on\"`) or `--rule <rule>` does."
    );
    out
}

/// The `explain <rule>` page, or a did-you-mean usage error.
pub fn run_explain(registry: &RuleRegistry, rule: &str, color: bool) -> CheckOutput {
    let p = Palette::pick(color);
    match registry.doc(rule) {
        Some(doc) => {
            let mut out = String::new();
            let _ = writeln!(out, "{}{}{}", p.bold, doc.name, p.reset);
            let _ = writeln!(out, "  {}", doc.summary);
            if crate::rules::docs::OFF_BY_DEFAULT.contains(&doc.name.as_ref()) {
                let _ = writeln!(
                    out,
                    "  Off by default: turn it on with `\"{}\": \"on\"` in the config `rules`, \
                     or `--rule {}`.",
                    doc.name, doc.name
                );
            }
            let _ = writeln!(out);
            let _ = writeln!(out, "{}", doc.explanation);
            let _ = writeln!(out);
            if !doc.example.is_empty() {
                let _ = writeln!(out, "{}Example:{}", p.bold, p.reset);
                for line in doc.example.lines() {
                    let _ = writeln!(out, "  {line}");
                }
                let _ = writeln!(out);
            }
            let _ = writeln!(out, "{}Fix:{}", p.bold, p.reset);
            let _ = writeln!(out, "  {}", doc.fix);
            let options = registry.options_of(rule);
            if !options.is_empty() {
                let _ = writeln!(out);
                let _ = writeln!(out, "{}Options:{}", p.bold, p.reset);
                for o in options {
                    let _ = writeln!(
                        out,
                        "  {} (default {}): {}",
                        o.name,
                        o.default_text(),
                        o.doc
                    );
                }
            }
            CheckOutput {
                stdout: out,
                stderr: String::new(),
                exit_code: EXIT_OK,
            }
        }
        None => {
            let mut err = String::new();
            let _ = writeln!(err, "[error] unknown rule `{rule}`");
            let suggestions: Vec<&str> = registry
                .docs()
                .map(|d| d.name.as_ref())
                .filter(|n: &&str| {
                    n.contains(rule)
                        || rule.contains(n)
                        || n.split('-').any(|part| rule.contains(part))
                })
                .collect();
            if !suggestions.is_empty() {
                let _ = writeln!(err, "did you mean: {}?", suggestions.join(", "));
            } else {
                let _ = writeln!(err, "run `reactant rules` for the list of valid names");
            }
            CheckOutput::usage(err)
        }
    }
}
