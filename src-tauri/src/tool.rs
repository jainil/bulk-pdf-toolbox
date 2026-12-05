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

/// The worker's exit codes, shared by every op. Mirrors the constants in
/// `resources/worker/bpt_ops/common.py`; a test parses that file to catch
/// drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum WorkerCode {
    Ok = 0,
    InvalidInput = 2,
    RuntimeMissing = 3,
    OutputError = 4,
    /// Tool-defined: "already has text", "no text", "no savings".
    NothingToDo = 6,
    Encrypted = 8,
    Crashed = 15,
    Signed = 20,
}

impl WorkerCode {
    pub const ALL: [WorkerCode; 8] = [
        WorkerCode::Ok,
        WorkerCode::InvalidInput,
        WorkerCode::RuntimeMissing,
        WorkerCode::OutputError,
        WorkerCode::NothingToDo,
        WorkerCode::Encrypted,
        WorkerCode::Crashed,
        WorkerCode::Signed,
    ];

    pub fn from_code(c: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|w| *w as i32 == c)
    }

    /// The Python constant's name.
    pub fn python_name(self) -> &'static str {
        match self {
            WorkerCode::Ok => "OK",
            WorkerCode::InvalidInput => "INVALID_INPUT",
            WorkerCode::RuntimeMissing => "RUNTIME_MISSING",
            WorkerCode::OutputError => "OUTPUT_ERROR",
            WorkerCode::NothingToDo => "NOTHING_TO_DO",
            WorkerCode::Encrypted => "ENCRYPTED",
            WorkerCode::Crashed => "CRASHED",
            WorkerCode::Signed => "SIGNED",
        }
    }
}

/// The standard meaning of a worker exit, for every code but
/// [`WorkerCode::NothingToDo`] (which each tool words itself). `signed` is
/// the message for a skipped signed file.
pub fn common_exit(exit: &WorkerExit, signed: &str) -> ExitOutcome {
    use ExitOutcome::*;
    let failed = |retryable, kind, message| Failed {
        retryable,
        kind,
        message,
    };
    match exit.code.map(|c| (c, WorkerCode::from_code(c))) {
        Some((_, Some(WorkerCode::Ok))) => Done {
            message: None,
            extra: exit.extra.clone(),
        },
        Some((_, Some(WorkerCode::InvalidInput))) => failed(
            false,
            ErrorKind::InvalidInput,
            exit.detail_or("Invalid or unsupported PDF"),
        ),
        Some((_, Some(WorkerCode::RuntimeMissing))) => Fatal {
            message: exit.detail_or("A required component of the app is missing"),
        },
        Some((_, Some(WorkerCode::OutputError))) => failed(
            true,
            ErrorKind::OutputError,
            exit.detail_or("Could not write the output"),
        ),
        Some((_, Some(WorkerCode::Encrypted))) => failed(
            false,
            ErrorKind::Encrypted,
            "Encrypted or password-protected PDF".into(),
        ),
        Some((_, Some(WorkerCode::Signed))) => Skipped {
            kind: ErrorKind::DigitallySigned,
            message: signed.into(),
            extra: exit.extra.clone(),
        },
        Some((_, Some(WorkerCode::Crashed))) => failed(
            true,
            ErrorKind::Crashed,
            exit.detail_or("The worker crashed"),
        ),
        Some((c, _)) => failed(
            true,
            ErrorKind::Other,
            format!("{} (exit {c})", exit.detail_or("Failed")),
        ),
        None => failed(
            true,
            ErrorKind::Crashed,
            match exit.signal {
                Some(s) => format!("Worker crashed (signal {s}) — possibly out of memory"),
                None => "Worker exited unexpectedly".into(),
            },
        ),
    }
}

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

/// How `add_paths` groups files (Merge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grouping {
    /// One group per added folder, instead of one list for everything.
    pub per_folder: bool,
    /// With `per_folder`: one group per folder that directly holds files.
    pub leaf_folders: bool,
    /// Order files by modification time instead of by name.
    pub by_modified: bool,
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

    /// How added files become jobs: one per file (`None`), or ordered groups
    /// (Merge).
    fn grouping(_s: &Self::Settings) -> Option<Grouping> {
        None
    }

    /// After a successful run, before commit: settle outputs that could only
    /// be named once the worker had run (Split's parts). `taken` holds the
    /// outputs other running jobs reserved.
    fn finalize(
        _job: &Job,
        _plan: &mut OutputPlan,
        _exit: &WorkerExit,
        _s: &ToolSettings<Self::Settings>,
        _taken: &HashSet<PathBuf>,
    ) -> Result<(), PlanError> {
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The Rust and Python exit-code tables must agree.
    #[test]
    fn worker_codes_match_python() {
        let py = include_str!("../resources/worker/bpt_ops/common.py");
        let start = py
            .find("# ---------------------------------------------------------------- exit codes")
            .unwrap();
        let end = py.find("# end of exit codes").unwrap();
        let mut found = Vec::new();
        for line in py[start..end].lines() {
            let line = line.split('#').next().unwrap().trim();
            if let Some((name, value)) = line.split_once('=') {
                found.push((
                    name.trim().to_string(),
                    value.trim().parse::<i32>().unwrap(),
                ));
            }
        }
        let rust: Vec<(String, i32)> = WorkerCode::ALL
            .iter()
            .map(|w| (w.python_name().to_string(), *w as i32))
            .collect();
        assert_eq!(found, rust);
    }

    #[test]
    fn common_exit_meanings() {
        let e = |code| WorkerExit {
            code,
            ..WorkerExit::default()
        };
        assert!(matches!(
            common_exit(&e(Some(0)), ""),
            ExitOutcome::Done { .. }
        ));
        assert!(matches!(
            common_exit(&e(Some(8)), ""),
            ExitOutcome::Failed {
                kind: ErrorKind::Encrypted,
                retryable: false,
                ..
            }
        ));
        assert!(matches!(
            common_exit(&e(Some(20)), "s"),
            ExitOutcome::Skipped {
                kind: ErrorKind::DigitallySigned,
                ..
            }
        ));
        assert!(matches!(
            common_exit(&e(Some(3)), ""),
            ExitOutcome::Fatal { .. }
        ));
        assert!(matches!(
            common_exit(&e(None), ""),
            ExitOutcome::Failed {
                kind: ErrorKind::Crashed,
                retryable: true,
                ..
            }
        ));
    }
}
