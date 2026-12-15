//! JSON renderer (schema v3, documented in docs/usage.md).
//!
//! The DTOs moved here from the binary verbatim, field for field — the wire
//! schema, not the crate boundary, is the stability contract. The whole
//! document is one `String` (stdout side); stderr keeps verbose/warning
//! chatter, so stdout is always exactly one valid JSON document.

use std::path::Path;

use serde::Serialize;

use crate::ir::FileTable;
use crate::rules::{Diagnostic, Note, ResolveTarget, Severity, Step};

use super::locations::LocationIndex;
use super::report::CheckReport;
use crate::assumptions::Assumption;

#[derive(Serialize)]
struct JsonReport<'a> {
    version: u32,
    files_analyzed: usize,
    parse_errors: Vec<JsonParseError>,
    diagnostics: Vec<JsonDiagnostic<'a>>,
    /// What the run knows it did not read. Non-empty means `summary.errors` and
    /// `summary.warnings` are a lower bound, not a verdict (#9, #47).
    blind_spots: Vec<JsonBlindSpot<'a>>,
    /// The assumptions the run declared (ADR-048), by name: the premises the
    /// findings were computed under. Always present, empty by default.
    assumptions: Vec<&'static str>,
    /// The value of each valued assumption in force (`foreignRealmFiles`:
    /// its globs), by name. Present only when one is: a run that declares
    /// none is byte-identical to one before the field existed.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    assumption_values: std::collections::BTreeMap<&'static str, &'a [String]>,
    /// Present, `true`, only under `warnUnfollowedHandOvers`: a setter handed
    /// to program code the analysis does not follow is a warning in this
    /// run, not an info. A run without it is byte-identical to one before
    /// the field existed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    warn_unfollowed_hand_overs: bool,
    /// Present only under `--follow-imports` (#138): what the run read beyond
    /// the named paths, and what it found there and is not reporting.
    #[serde(skip_serializing_if = "Option::is_none")]
    followed: Option<JsonFollowed<'a>>,
    summary: JsonSummary,
}

#[derive(Serialize)]
struct JsonFollowed<'a> {
    /// Source files reached through resolved import edges.
    files: usize,
    examples: &'a [String],
    /// Findings anchored to components defined in those files. They are real
    /// and were computed; the report omits them because the user named other
    /// paths. Naming these paths reports them.
    withheld: usize,
    withheld_examples: &'a [String],
}

#[derive(Serialize)]
struct JsonBlindSpot<'a> {
    /// `unresolved-aliases` | `unparsed-files` | `unread-imports`
    kind: &'a str,
    count: usize,
    detail: &'a str,
}

#[derive(Serialize)]
struct JsonParseError {
    file: String,
    message: String,
    /// `false` when the file was dropped from the run instead of recovered:
    /// its findings are missing, not absent.
    analyzed: bool,
}

#[derive(Serialize)]
struct JsonDiagnostic<'a> {
    rule: &'a str,
    severity: &'static str,
    /// Registry display name; collision-disambiguated (`Page@src/a/page.tsx`).
    /// The component the row is reported as: of `components`, the first whose
    /// own row has this `severity`.
    component: &'a str,
    /// Every component the finding is reported through, in report order
    /// (schema v3: one row per finding, not per component; `--per-component`
    /// restores the v2 rows, each with only its own component here).
    components: Vec<&'a str>,
    /// The file `line`/`col` point into — the anchor's own file, which for a
    /// finding inside a cross-file inlined hook is *not* `component_file`
    /// (schema v2; v1 reported the component's file here and so paired it with
    /// a line number from another file). Falls back to `component_file` when
    /// the diagnostic carries no range.
    file: Option<String>,
    /// The component's defining file — what `file` meant in schema v1.
    component_file: Option<String>,
    /// 1-indexed; null when the diagnostic has no source range.
    line: Option<u32>,
    /// 0-indexed; null when the diagnostic has no source range.
    col: Option<u32>,
    hook_label: Option<usize>,
    var: Option<&'a str>,
    message: &'a str,
    notes: Vec<JsonNote<'a>>,
    /// The setters a hand-over row stands for (#377), every one, where the
    /// message names the first few. Absent on every other row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    setters: Vec<JsonSetter<'a>>,
    /// A dispatch row's call (#407), at `line`/`col`, whose listeners write
    /// the `setters`. Absent on every other row.
    #[serde(skip_serializing_if = "Option::is_none")]
    dispatch: Option<&'a str>,
    /// The cycles a loop row stands for, every one, where the message names
    /// the first few. Absent on every other row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cycles: Vec<JsonCycle<'a>>,
}

/// One cycle of a loop row.
#[derive(Serialize)]
struct JsonCycle<'a> {
    /// The component it is reported in.
    component: &'a str,
    /// The cycle as the message names it, from that component.
    path: &'a str,
    steps: Vec<JsonCycleStep<'a>>,
}

/// One step of a cycle: a write a component's effect (or render) makes,
/// which a change of `from` re-runs.
#[derive(Serialize)]
struct JsonCycleStep<'a> {
    /// The component whose effect or render makes the write.
    component: &'a str,
    from: JsonSlot<'a>,
    /// The state it writes.
    state: JsonSlot<'a>,
    /// Where it writes it.
    file: Option<String>,
    line: Option<u32>,
    col: Option<u32>,
    /// dep | versioned | props | every-render | read | mount | render
    reruns: &'static str,
    /// Why the analysis could not prove the step; null for a proven one.
    unproven: Option<JsonUnproven<'a>>,
}

#[derive(Serialize)]
struct JsonSlot<'a> {
    /// The component owning the state; null for a library store.
    component: Option<&'a str>,
    state: &'a str,
}

#[derive(Serialize)]
struct JsonUnproven<'a> {
    /// store | listener | handed-to-package | handed | later | unmounted |
    /// moved | fresh | value | deferred | versioned | props | every-render | read | mount
    kind: &'static str,
    why: &'a str,
}

/// One setter of a hand-over row (#377).
#[derive(Serialize)]
struct JsonSetter<'a> {
    /// The setter's name; null for a slot the source binds to no name.
    name: Option<&'a str>,
    /// The component whose state it sets, when not the row's component
    /// (`cross-setter-in-render`); null otherwise.
    parent: Option<&'a str>,
    /// What it was handed through, when that is not the setter; else null.
    through: Option<&'a str>,
    /// The name the row's component holds a parent's setter by at the
    /// hand-over (a one-setter row's `var`); null for its own setter.
    var: Option<&'a str>,
}

/// One typed witness step (ADR-019). `message` is the rendered prose; `kind`
/// plus the kind-specific optional fields carry the structured form.
#[derive(Serialize)]
struct JsonNote<'a> {
    message: &'a str,
    /// binding | resolve | call | write | store-write | read | branch |
    /// cycle-edge | widen | mutate | capture | init-once | forward | rerender
    kind: &'static str,
    hook_label: Option<usize>,
    /// File the note's position points into — may differ from the
    /// diagnostic's `file` when the step lives in a cross-file inlined hook.
    file: Option<String>,
    line: Option<u32>,
    col: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    var: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    /// `import:<path>` | `local-fn` | `setter` | `unknown`
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    callee: Option<&'a str>,
    /// setter | effectful | pure-cheap | unknown
    #[serde(skip_serializing_if = "Option::is_none")]
    effect_class: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slot: Option<usize>,
    /// fresh | same-as-current | unknown
    #[serde(skip_serializing_if = "Option::is_none")]
    value_class: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    what: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desc: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    iteration: Option<u32>,
}

#[derive(Serialize)]
struct JsonSummary {
    errors: usize,
    warnings: usize,
    infos: usize,
    /// The Info rows the run computed and `diagnostics` leaves out because
    /// `--info` was not given, counted as `infos` would count them; 0 under
    /// `--info`, where they are in `diagnostics`.
    hidden_infos: usize,
    /// Of `hidden_infos`, the hand-over rows of `setter-in-render` /
    /// `cross-setter-in-render` (one per site that hands setters to code the
    /// analysis does not see or does not follow), and the setters they list.
    hidden_hand_overs: usize,
    hidden_hand_over_setters: usize,
    /// Of those, the rows (and their setters) whose code is a package's; the
    /// others are the program's, which `warnUnfollowedHandOvers` makes
    /// warnings.
    hidden_package_hand_overs: usize,
    hidden_package_hand_over_setters: usize,
    components_analyzed: usize,
    exit_code: i32,
}

fn severity_str(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

fn to_json_note<'a>(
    n: &'a Note,
    files: &FileTable,
    display: &dyn Fn(&Path) -> String,
) -> JsonNote<'a> {
    let mut j = JsonNote {
        message: &n.message,
        kind: n.step.kind(),
        hook_label: n.hook_label,
        file: n.range.and_then(|r| files.path(r.file)).map(display),
        line: n.range.map(|r| r.line),
        col: n.range.map(|r| r.col),
        var: None,
        name: None,
        target: None,
        callee: None,
        effect_class: None,
        slot: None,
        value_class: None,
        what: None,
        desc: None,
        from: None,
        to: None,
        iteration: None,
    };
    match &n.step {
        Step::Binding { var } => j.var = Some(var),
        Step::Resolve { name, target } => {
            j.name = Some(name);
            j.target = Some(match target {
                ResolveTarget::Import(p) => format!("import:{}", p.display()),
                ResolveTarget::LocalFn => "local-fn".into(),
                ResolveTarget::Setter => "setter".into(),
                ResolveTarget::Unknown => "unknown".into(),
            });
        }
        Step::Call { callee, class } => {
            j.callee = Some(callee);
            j.effect_class = Some(match class {
                crate::rules::EffectClass::Setter => "setter",
                crate::rules::EffectClass::Effectful => "effectful",
                crate::rules::EffectClass::PureCheap => "pure-cheap",
                crate::rules::EffectClass::Unknown => "unknown",
            });
        }
        Step::Write { slot, value } => {
            j.slot = Some(*slot);
            j.value_class = Some(match value {
                crate::rules::ValueClass::Fresh => "fresh",
                crate::rules::ValueClass::SameAsCurrent => "same-as-current",
                crate::rules::ValueClass::Unknown => "unknown",
            });
        }
        Step::StoreWrite { callee } => j.callee = Some(callee),
        Step::Read { what } => j.what = Some(what),
        Step::Branch { desc } => j.desc = Some(desc),
        Step::CycleEdge { from, to } => {
            j.from = Some(from);
            j.to = Some(to);
        }
        Step::Widen { slot, iteration } => {
            j.slot = Some(*slot);
            j.iteration = Some(*iteration);
        }
        Step::Mutate { target } => j.what = Some(target),
        Step::Capture { what } => j.what = Some(what),
        Step::InitOnce { slot } => j.slot = Some(*slot),
        // The props that carry the value are named in the message.
        Step::Forward { from, to, .. } => {
            j.from = Some(from);
            j.to = Some(to);
        }
        Step::Rerender { component, .. } => j.what = Some(component),
    }
    j
}

fn to_json_diag<'a>(
    d: &'a Diagnostic,
    component: &'a str,
    components: Vec<&'a str>,
    file: Option<&'a Path>,
    files: &FileTable,
    display: &dyn Fn(&Path) -> String,
) -> JsonDiagnostic<'a> {
    let anchor_file = d.range.and_then(|r| files.path(r.file)).map(display);
    JsonDiagnostic {
        rule: &d.rule,
        severity: severity_str(d.severity()),
        component,
        components,
        file: anchor_file.or_else(|| file.map(display)),
        component_file: file.map(display),
        line: d.range.map(|r| r.line),
        col: d.range.map(|r| r.col),
        hook_label: d.hook_label,
        var: d.var.as_deref(),
        message: &d.message,
        notes: d
            .notes
            .iter()
            .map(|n| to_json_note(n, files, display))
            .collect(),
        setters: d
            .setters
            .iter()
            .map(|s| JsonSetter {
                name: s.name.as_deref(),
                parent: s.parent.as_deref(),
                through: s.through.as_deref(),
                var: s.var.as_deref(),
            })
            .collect(),
        dispatch: d.dispatch.as_ref().map(|r| r.call.as_str()),
        cycles: d
            .cycles
            .iter()
            .map(|c| JsonCycle {
                component: &c.component,
                path: &c.path,
                steps: c
                    .steps
                    .iter()
                    .map(|s| JsonCycleStep {
                        component: &s.carrier,
                        from: JsonSlot {
                            component: s.from.component.as_deref(),
                            state: &s.from.state,
                        },
                        state: JsonSlot {
                            component: s.to.component.as_deref(),
                            state: &s.to.state,
                        },
                        file: s.site.and_then(|r| files.path(r.file)).map(display),
                        line: s.site.map(|r| r.line),
                        col: s.site.map(|r| r.col),
                        reruns: s.reruns,
                        unproven: s
                            .unproven
                            .as_ref()
                            .map(|(kind, why)| JsonUnproven { kind, why }),
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub fn render(
    report: &CheckReport,
    locations: &LocationIndex,
    display: &dyn Fn(&Path) -> String,
) -> String {
    let diagnostics: Vec<JsonDiagnostic> = locations
        .rows(&report.components)
        .map(|(d, ci, consumers)| {
            let c = &report.components[ci];
            let names = consumers
                .iter()
                .map(|&o| report.components[o].name.as_str())
                .collect();
            to_json_diag(
                d,
                &c.name,
                names,
                c.file.as_deref(),
                &report.file_table,
                display,
            )
        })
        .collect();

    let doc = JsonReport {
        version: 3,
        files_analyzed: report.files_analyzed,
        parse_errors: report
            .parse_errors
            .iter()
            .map(|e| JsonParseError {
                file: display(&e.file),
                message: e.message.clone(),
                analyzed: e.analyzed,
            })
            .collect(),
        diagnostics,
        blind_spots: report
            .blind_spots
            .iter()
            .map(|b| JsonBlindSpot {
                kind: b.kind,
                count: b.count,
                detail: &b.detail,
            })
            .collect(),
        assumptions: report
            .assumptions
            .in_force()
            .iter()
            .map(|a| a.name())
            .collect(),
        assumption_values: report
            .assumptions
            .holds(Assumption::ForeignRealmFiles)
            .then(|| {
                (
                    Assumption::ForeignRealmFiles.name(),
                    report.assumptions.foreign_realm_files.as_slice(),
                )
            })
            .into_iter()
            .collect(),
        warn_unfollowed_hand_overs: report.warn_unfollowed_hand_overs,
        followed: report.followed.as_ref().map(|f| JsonFollowed {
            files: f.files,
            examples: &f.examples,
            withheld: f.withheld,
            withheld_examples: &f.withheld_examples,
        }),
        summary: JsonSummary {
            errors: locations.errors,
            warnings: locations.warnings,
            infos: locations.infos,
            hidden_infos: report.hidden.infos,
            hidden_hand_overs: report.hidden.hand_overs,
            hidden_hand_over_setters: report.hidden.setters,
            hidden_package_hand_overs: report.hidden.package_hand_overs,
            hidden_package_hand_over_setters: report.hidden.package_setters,
            components_analyzed: report.components.len(),
            exit_code: report.exit_code,
        },
    };

    // Serialization of these DTOs cannot fail (no maps with non-string keys,
    // no floats); unwrap is safe.
    serde_json::to_string_pretty(&doc).unwrap() + "\n"
}
