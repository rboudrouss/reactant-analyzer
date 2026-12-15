pub mod analysis_result;
pub mod calls;
pub mod cfg_analyzer;
pub mod churn;
pub mod component_cache;
pub mod component_registry;
pub mod contexts;
pub mod dominance;
pub mod eval;
pub mod fixpoint;
pub mod function_registry;
pub mod guards;
pub mod hook_registry;
pub(crate) mod listeners;
pub mod module_scope;
mod options;
pub mod program_relations;
pub mod program_result;
pub mod purity;
pub mod reducers;
pub mod registrations;
pub mod render_deps;
pub mod root_detector;
pub mod seeds;
pub mod setters;
pub mod store;
pub mod symbol_graph;
pub mod timing;
pub mod triggers;
pub mod written;

pub use analysis_result::{
    AnalysisResult, EffectInfo, HandlerInfo, HookCallInfo, HookKind, InlineKind, InlineOrigin,
    WidenEvent,
};
pub use calls::{CallRelation, Escapes, Targets};
pub use cfg_analyzer::analyze_cfg;
pub use churn::{
    Carrier, ChurnCycle, ChurnEdge, ChurnGraph, EdgeStrength, EdgeWhy, EveryRender, Mounts,
    Obstacle, Trigger,
};
pub use component_cache::ComponentCache;
pub use component_registry::{ComponentKey, ComponentRegistry};
pub use dominance::{DominatorTree, compute_dominators, dominates, on_all_paths};
pub use eval::{ConvergedEval, Eval, eval_in_stores};
pub use fixpoint::{
    Config, ProgramFacts, analyze_component, analyze_component_as, analyze_component_inter,
    analyze_program, analyze_program_defining,
};
pub use function_registry::{FunctionKey, FunctionRegistry};
pub use hook_registry::{HookKey, HookRegistry};
pub use module_scope::ModuleScope;
pub use program_relations::ProgramRelations;
pub use program_result::{
    AnalysisStats, CallSite, ComponentCallGraph, FreshDeps, ProgramAnalysisResult, SiteFacts,
};
pub use reducers::{ProgramReducers, Reducer, Reducers};
pub use registrations::{Firing, Pairing, Registrar, Registration, Timing};
pub use root_detector::RootStrategy;
pub use seeds::{SeedSync, SlotSeed};
pub use setters::{
    BodyCall, Handover, SlotRead, SlotWriter, WriterPhase, WriterRegion, collect_body_calls,
    collect_slot_reads,
};
pub use store::{cell_name, cell_slots, is_cell};
pub use symbol_graph::{SymbolGraph, SymbolKind, SymbolNode};
pub use triggers::{
    Always, EffectTrigger, Rerun, dep_is_fresh, fresh_deps, fresh_deps_when_object, triggers_of,
};
pub use written::{Change, SiteEnvs, Written};
