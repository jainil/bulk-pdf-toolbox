//! Every tool's engine, keyed by tool id.

use std::sync::Arc;

use indexmap::IndexMap;

use crate::engine::{Engine, EventSink, QueueControl};
use crate::runtime::OcrRuntime;
use crate::shared::Shared;
use crate::tool::Tool;

pub struct Engines {
    map: IndexMap<&'static str, Arc<dyn QueueControl>>,
    shared: Shared,
}

impl Engines {
    pub fn new(shared: Shared) -> Self {
        Engines {
            map: IndexMap::new(),
            shared,
        }
    }

    /// Create tool `T`'s engine (restoring its saved queue from `dir`) and
    /// start its loops.
    pub fn add<T: Tool>(
        &mut self,
        sink: impl EventSink,
        dir: std::path::PathBuf,
        runtime: Result<OcrRuntime, String>,
    ) -> Arc<Engine<T>> {
        let e = Engine::<T>::with_shared(sink, dir, runtime, self.shared.clone());
        e.spawn_loops();
        self.map.insert(T::ID, e.clone());
        e
    }

    pub fn get(&self, tool: &str) -> Result<&Arc<dyn QueueControl>, String> {
        self.map
            .get(tool)
            .ok_or_else(|| format!("Unknown tool: {tool}"))
    }

    pub fn ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.map.keys().copied()
    }

    /// Whether any tool has a file in progress (quit needs confirmation).
    pub fn is_busy(&self) -> bool {
        self.map.values().any(|e| e.is_busy())
    }

    /// Kill every tool's workers and save every queue: before quitting or
    /// installing an update.
    pub fn shutdown_all(&self) {
        for e in self.map.values() {
            e.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ocr::Ocr;

    struct Null;
    impl EventSink for Null {
        fn emit(&self, _: &str, _: serde_json::Value) {}
    }

    #[tokio::test]
    async fn routes_by_tool_and_shuts_everything_down() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = Engines::new(Shared::new());
        e.add::<Ocr>(Null, dir.path().to_path_buf(), Err("none".into()));
        assert_eq!(e.ids().collect::<Vec<_>>(), ["ocr"]);
        assert!(e.get("ocr").is_ok());
        assert_eq!(e.get("nope").err(), Some("Unknown tool: nope".into()));
        assert!(!e.is_busy());
        e.shutdown_all();
        assert!(dir.path().join("ocr-queue.json").is_file(), "queue saved");
    }
}
