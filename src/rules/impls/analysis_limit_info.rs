use crate::ir::hooks::HookEntry;
use crate::rules::RuleCtx;

use crate::rules::{Diagnostic, Rule};

/// Emits `Info` diagnostics when the analyser deliberately truncates analysis
/// to preserve soundness.  Each site is a potential source of false negatives.
///
/// Six cases:
/// - `recursion-cutoff` — component references itself (directly or transitively);
///   the recursive call is resolved to ⊤.
/// - `unknown-component` — component instantiates a child not found in the
///   analysis registry (imported from an unanalyzed file); props and effects of
///   that child are treated as ⊤.
/// - `ambiguous-component` — several analysed files define the child's name and
///   the call site does not say which; the child is treated as unknown (#7).
/// - `value-component` — the element's type is a value a scope binds that the
///   analysis does not resolve; the child is treated as unknown (#392).
/// - `callback-depth-cap` — callback inlining reached MAX_INLINE_DEPTH; deeper
///   HOF chains (`.then(() => .then(…))`) not descended.
/// - `unknown-hook` — custom hook call whose source is not in the registry and
///   has no `HookSummary`; its internals are opaque (FN possible).
/// - `inline-budget` — utility inlining used up `Config::max_inline_depth`
///   splices for this component; the utility calls still standing stay ⊤.
pub struct AnalysisLimitInfo;

impl AnalysisLimitInfo {
    pub(crate) const NAME: &'static str = "analysis-limit";
}

impl Rule for AnalysisLimitInfo {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn reads_models(&self) -> bool {
        true
    }

    fn check(&self, ctx: &RuleCtx) -> Vec<Diagnostic> {
        let (result, component) = (ctx.program(), ctx.component());
        let mut diags = vec![];
        let stats = &result.stats;

        for (caller, callee) in &stats.recursive_component_refs {
            if *caller == component {
                let callee = result.display_name(*callee);
                diags.push(Diagnostic::info(
                    "analysis-limit",
                    format!(
                        "recursive component reference `{callee}` is not followed, so \
                             its props are treated as unknown; cross-component cycles \
                             are not fully analysed (FN possible)"
                    ),
                ));
            }
        }

        for (caller, callee) in &stats.unknown_component_refs {
            if *caller == component {
                diags.push(Diagnostic::info(
                    "analysis-limit",
                    format!(
                        "component `{callee}` was not found in the analysis registry. \
                             Pass its file on the command line to analyse it (FN possible)"
                    ),
                ));
            }
        }

        for (caller, callee) in &stats.ambiguous_component_refs {
            if *caller == component {
                diags.push(Diagnostic::info(
                    "analysis-limit",
                    format!(
                        "several analysed files define a component called `{callee}` and \
                             this reference does not resolve to one of them, so the child \
                             is treated as unknown. Import it explicitly from its file \
                             (FN possible)"
                    ),
                ));
            }
        }

        for (caller, callee) in &stats.value_component_refs {
            if *caller == component {
                diags.push(Diagnostic::info(
                    "analysis-limit",
                    format!(
                        "the element `<{callee}>` takes its type from a value this \
                             component binds (a prop, a parameter, a local), which the \
                             analysis does not resolve, so the child is treated as \
                             unknown (FN possible)"
                    ),
                ));
            }
        }

        if stats.callback_depth_capped.contains(&component) {
            diags.push(Diagnostic::info(
                "analysis-limit",
                format!(
                    "callback inlining reached the depth cap ({}), so \
                         deeper HOF chains are not descended (FN possible on nested callbacks)",
                    crate::domains::interp::MAX_INLINE_DEPTH
                ),
            ));
        }

        if stats.inline_budget_exhausted.contains(&component) {
            diags.push(Diagnostic::info(
                "analysis-limit",
                "utility inlining ran out of splice budget here, so the remaining \
                 utility calls are treated as unknown (FN possible); raise \
                 `max_inline_depth` to inline more",
            ));
        }

        // Unknown custom hooks survived expand_custom_hooks (not in HookRegistry or SummaryRegistry).
        if let Some(comp_result) = result.components.get(&component) {
            for call in &comp_result.hook_calls {
                // Not `kind == Custom`: a summarized library hook is a custom
                // hook whose abstraction is known, and it keeps its row so
                // rules-of-hooks checks can see the call site. `opaque` is the
                // fact this Info is about.
                if !call.opaque {
                    continue;
                }
                let name = comp_result.hooks.iter().find_map(|h| match h {
                    HookEntry::Custom { label, name, .. } if *label == call.label => {
                        Some(name.clone())
                    }
                    _ => None,
                });
                let name = name.unwrap_or_else(|| format!("<hook:{}>", call.label));
                let mut d = Diagnostic::info(
                    "analysis-limit",
                    format!(
                        "hook `{name}` was not found in the registry. \
                         Pass its source file or add a HookSummary to analyse it (FN possible)"
                    ),
                )
                .with_label(call.label);
                if let Some(span) = call.span {
                    d = d.with_range(span);
                }
                diags.push(d);
            }
        }

        // What the model of `useSyncExternalStore` cannot state: the store
        // is the program's own code.
        if let Some(comp_result) = result.components.get(&component) {
            for row in &comp_result.hook_provenance {
                if !(row.react && row.origin_hook == "useSyncExternalStore") {
                    continue;
                }
                let mut d = Diagnostic::info(
                    "analysis-limit",
                    "what the program writes into the store `useSyncExternalStore` \
                     reads is not followed, nor is it proven that `getSnapshot` hands \
                     back one value until the store changes (FN possible)",
                )
                .with_label(row.label);
                if let Some(span) = row.span {
                    d = d.with_range(span);
                }
                diags.push(d);
            }
        }

        // A deps argument the engine could not read (`useMemo(fn, deps)`). The
        // hook is gated by a list of which not one element is visible, so
        // every deps-based rule is running blind on it — and `registry.rs`
        // keys the suspension of "verified:" assurances off this Info, which
        // is how a component stops publishing a universal over a hook nobody
        // could check.
        if let Some(comp_result) = result.components.get(&component) {
            for info in comp_result.effect_info.values() {
                if !info.deps_are_opaque() {
                    continue;
                }
                let mut d = Diagnostic::info(
                    "analysis-limit",
                    "the deps argument here is not a written array, so its entries \
                     cannot be enumerated, and deps checks run with nothing declared \
                     (FP possible, and FN on whatever the list does gate)",
                )
                .with_label(info.label);
                if let Some(span) = info.span {
                    d = d.with_range(span);
                }
                diags.push(d);
            }
        }

        diags
    }
}
