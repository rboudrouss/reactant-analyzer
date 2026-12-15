//! What React's own hooks do, written as custom hooks and inlined as one is
//! (ADR-050).

use std::path::PathBuf;
use std::sync::LazyLock;

use crate::ir::hook_ir::HookIR;
use crate::resolver::{DefaultImportResolver, MemFileSystem, lower_files_with};

/// The models, by the file name of the package they describe.
static MODELS: LazyLock<Vec<HookIR>> = LazyLock::new(|| {
    let files = [
        ("react.tsx", include_str!("react.tsx")),
        ("react-dom.tsx", include_str!("react_dom.tsx")),
    ]
    .map(|(name, source)| (PathBuf::from(name), source.to_string()));
    let paths: Vec<PathBuf> = files.iter().map(|(path, _)| path.clone()).collect();
    let fs = MemFileSystem::from_map(files);
    lower_files_with(&fs, &paths, &DefaultImportResolver::default()).hooks
});

/// The model of `package`'s hook `name` (`package` is `react` or
/// `react-dom`).
pub fn model(package: &str, name: &str) -> Option<&'static HookIR> {
    let file = format!("{package}.tsx");
    MODELS
        .iter()
        .find(|h| h.name == name && h.file.file_name().is_some_and(|f| f == file.as_str()))
}

/// Is `model` the hook that hands back a value late, rendering its component
/// once more for it? Its parameter is that value.
pub fn defers_its_argument(model: &HookIR) -> bool {
    model.name == "useDeferredValue"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_lowers() {
        for name in [
            "useTransition",
            "useDeferredValue",
            "useSyncExternalStore",
            "useActionState",
            "useOptimistic",
            "useDebugValue",
        ] {
            assert!(model("react", name).is_some(), "{name}");
        }
        for name in ["useFormState", "useFormStatus"] {
            assert!(model("react-dom", name).is_some(), "{name}");
        }
    }
}
