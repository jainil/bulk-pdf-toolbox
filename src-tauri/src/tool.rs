//! What makes one tool different from another.
//!
//! The queue engine ([`crate::engine::Engine`]) is the same for every tool:
//! pause/resume, stall timeout, retries, crash-safe output, persistence and
//! keep-awake. A [`Tool`] supplies only the parts that differ: which files it
//! takes, where its output goes, what the Python worker is told to do, how
//! the worker's stages map onto one progress bar, and what its exit codes
//! mean.

use std::collections::HashSet;
use std::fmt::Debug;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::model::{ErrorKind, Job, ToolPart, ToolSettings};
use crate::output::{self, OutputPlan, PlanError};

/// How a worker ended, as far as the engine could tell.
#[derive(Debug, Clone, Default)]
pub struct WorkerExit {
    /// From the worker's `done` event, else the process exit code. `None`
    /// when the process died without one (killed by a signal).
    pub code: Option<i32>,
    /// Unix signal that killed the worker, if any.
    pub signal: Option<i32>,
    /// The `done` event's message, else the last error the worker logged.
    pub detail: Option<String>,
    /// Tool-specific result stats from the `done` event (`job.extra`).
    pub extra: Option<Value>,
    /// Files the worker reports having written (`artifact` events).
    pub artifacts: Vec<PathBuf>,
}

impl WorkerExit {
    /// The worker's own explanation, or `fallback`.
    pub fn detail_or(&self, fallback: &str) -> String {
        self.detail
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    }
}

/// What the engine should do with a job whose worker exited.
#[derive(Debug, Clone, PartialEq)]
pub enum ExitOutcome {
    /// Success: commit the output. `message` is shown on the row.
    Done {
        message: Option<String>,
        extra: Option<Value>,
    },
    /// Nothing written on purpose (already has text, no savings, ...).
    Skipped {
        kind: ErrorKind,
        message: String,
        extra: Option<Value>,
    },
    /// Failed; transient failures are retried up to `max_retries`.
    Failed {
        retryable: bool,
        kind: ErrorKind,
        message: String,
    },
    /// Every other file would fail the same way (runtime broken): put the
    /// file back in the queue, pause it and tell the user.
    Fatal { message: String },
}

pub trait Tool: Send + Sync + 'static {
    /// Stable id: event namespace, state file name, command argument.
    const ID: &'static str;
    /// Shown in messages, e.g. "Could not start the OCR worker".
    const NAME: &'static str;

    /// The tool-specific part of the settings.
    type Settings: ToolPart
        + Serialize
        + DeserializeOwned
        + Default
        + Clone
        + Debug
        + Send
        + Sync
        + 'static;

    /// Cheap name-based check, used while scanning folders.
    fn accepts(path: &Path) -> bool {
        is_pdf(path)
    }

    /// Content check of a file that [`Tool::accepts`].
    fn sniff(path: &Path) -> bool {
        has_pdf_magic(path)
    }

    /// Settings for a fresh install (per-tool suffix, parallelism...).
    fn default_settings() -> ToolSettings<Self::Settings> {
        let mut s = ToolSettings::<Self::Settings>::default();
        s.output.suffix = <Self::Settings as ToolPart>::OUTPUT.default_suffix.into();
        s
    }

    /// Where the job's output goes. `taken` holds outputs reserved by jobs
    /// that are running now.
    fn plan(
        job: &Job,
        s: &ToolSettings<Self::Settings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError>;

    /// The JSON job spec handed to the Python worker.
    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<Self::Settings>) -> Value;

    /// The share (start, end) of the overall progress bar a stage covers.
    fn stage_span(desc: &str) -> (f64, f64);

    /// What the worker's exit means.
    fn map_exit(exit: &WorkerExit, plan: &OutputPlan) -> ExitOutcome;

    /// Scheduler units (CPU threads) one running file uses.
    fn cpu_weight(_s: &Self::Settings) -> u32 {
        1
    }
}

/// `*.pdf`, not hidden and not one of our own partial outputs.
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        && !path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        && !output::is_partial_file(path)
}

/// Whether the file starts like a PDF.
pub fn has_pdf_magic(path: &Path) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 1024];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let n = f.read(&mut buf).unwrap_or(0);
    // The header may be preceded by junk; PDF readers accept it within 1 KB.
    buf[..n].windows(5).any(|w| w == b"%PDF-")
}
