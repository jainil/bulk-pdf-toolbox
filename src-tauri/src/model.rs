use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Done,
    Skipped,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_active(self) -> bool {
        matches!(self, JobStatus::Running | JobStatus::Paused)
    }
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            JobStatus::Done | JobStatus::Skipped | JobStatus::Failed | JobStatus::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Encrypted,
    InvalidInput,
    MissingInput,
    AlreadyHasText,
    /// Extract text: no page has a text layer (needs OCR first).
    NoText,
    /// Compress: the result wouldn't be meaningfully smaller.
    NoSavings,
    /// Split by bookmarks: the file has none.
    NoBookmarks,
    /// Digitally signed; skipped unless the user allows invalidating it.
    DigitallySigned,
    OutputExists,
    OutputError,
    MissingDependency,
    Timeout,
    Crashed,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: u64,
    /// The file the job is about. For a Merge group, the first source (the
    /// representative shown in lists); all sources are in `inputs`.
    pub input: PathBuf,
    /// Merge only: every source, in order. Empty for one-file jobs.
    #[serde(default)]
    pub inputs: Vec<PathBuf>,
    /// Merge only: the group's name (its folder's name, or "Merged").
    #[serde(default)]
    pub name: Option<String>,
    /// Merge only: the folder the group was made from (bulk merge).
    #[serde(default)]
    pub group_dir: Option<PathBuf>,
    /// An output path the user chose for this job (Merge's Save dialog).
    #[serde(default)]
    pub target: Option<PathBuf>,
    /// Directory the file was added relative to; used to mirror folder
    /// structure when writing into an output folder.
    pub base_dir: PathBuf,
    pub size_bytes: u64,
    pub status: JobStatus,
    pub stage: Option<String>,
    pub stage_current: f64,
    pub stage_total: Option<f64>,
    pub pages: Option<u32>,
    /// Overall 0..1 estimate across ocrmypdf's stages.
    pub progress: f64,
    /// The main output: the file written, or for Split the parts folder
    /// (or first part).
    pub output: Option<PathBuf>,
    /// Split only: every file written. Empty for one-output jobs.
    #[serde(default)]
    pub outputs: Vec<PathBuf>,
    pub output_size: Option<u64>,
    /// Small tool-specific result stats for the UI's columns, e.g.
    /// `{"partCount": 7}`, `{"savedBytes": 123}`, `{"pagesWithoutText": 3}`.
    #[serde(default)]
    pub extra: Option<Value>,
    pub message: Option<String>,
    pub error_kind: Option<ErrorKind>,
    pub attempts: u32,
    pub warnings: u32,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    /// Processing time excluding pauses, for the current/last attempt.
    pub active_ms: u64,
}

impl Job {
    pub fn new(id: u64, input: PathBuf, base_dir: PathBuf, size_bytes: u64) -> Self {
        Job {
            id,
            input,
            inputs: Vec::new(),
            name: None,
            group_dir: None,
            target: None,
            base_dir,
            size_bytes,
            status: JobStatus::Queued,
            stage: None,
            stage_current: 0.0,
            stage_total: None,
            pages: None,
            progress: 0.0,
            output: None,
            outputs: Vec::new(),
            output_size: None,
            extra: None,
            message: None,
            error_kind: None,
            attempts: 0,
            warnings: 0,
            started_at: None,
            finished_at: None,
            active_ms: 0,
        }
    }

    /// Put the job back in the queue, forgetting transient run state.
    pub fn reset_to_queued(&mut self) {
        self.status = JobStatus::Queued;
        self.stage = None;
        self.stage_current = 0.0;
        self.stage_total = None;
        self.progress = 0.0;
        self.active_ms = 0;
        self.started_at = None;
        self.finished_at = None;
        self.warnings = 0;
    }

    /// Forget the results of a previous run.
    pub fn clear_results(&mut self) {
        self.output = None;
        self.outputs.clear();
        self.output_size = None;
        self.extra = None;
    }

    /// All source files: `inputs` for a group, else just `input`.
    pub fn sources(&self) -> Vec<PathBuf> {
        if self.inputs.is_empty() {
            vec![self.input.clone()]
        } else {
            self.inputs.clone()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    /// Next to the original, with a suffix.
    Suffix,
    /// Into a chosen folder, mirroring the added folder structure.
    Folder,
    /// Replace the original (original goes to the Trash).
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    Rename,
    Overwrite,
    Skip,
}

/// Where and how a tool writes its results. Shared by every tool, but each
/// tool keeps its own copy (D6) so suffixes and folders differ per tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OutputSettings {
    pub output_mode: OutputMode,
    pub suffix: String,
    pub output_dir: Option<PathBuf>,
    pub conflict: ConflictPolicy,
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings {
            output_mode: OutputMode::Suffix,
            suffix: "_ocr".into(),
            output_dir: None,
            conflict: ConflictPolicy::Rename,
        }
    }
}

/// Queue behaviour shared by every tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunSettings {
    pub parallel_files: u32,
    pub max_retries: u32,
    /// Kill a file if it makes no progress for this many minutes of
    /// (unpaused) processing. 0 disables.
    pub stall_timeout_min: u32,
}

impl Default for RunSettings {
    fn default() -> Self {
        RunSettings {
            parallel_files: default_parallel().0,
            max_retries: 1,
            stall_timeout_min: 15,
        }
    }
}

/// (files at once, threads per file) for OCR on this machine.
pub fn default_parallel() -> (u32, u32) {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4) as u32;
    // ocrmypdf docs: start with ~sqrt(cpu) processes x sqrt(cpu) jobs.
    let parallel = (cpus as f64).sqrt().round().max(1.0) as u32;
    (parallel, (cpus / parallel).max(1))
}

/// All settings of one tool: its own options plus the shared output and run
/// parts. Every part is flattened, so the persisted JSON is one flat object
/// (exactly the shape v0.1 wrote for OCR).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ToolSettings<T> {
    #[serde(flatten)]
    pub tool: T,
    #[serde(flatten)]
    pub output: OutputSettings,
    #[serde(flatten)]
    pub run: RunSettings,
}

/// What a tool allows for its output; used to sanitize and validate the
/// shared [`OutputSettings`].
#[derive(Debug, Clone, Copy)]
pub struct OutputRules {
    /// Suffix used when the user clears the field.
    pub default_suffix: &'static str,
    /// Extension of the main output file, without the dot.
    pub extension: &'static str,
    /// Whether "Replace original" makes sense (not for Extract text).
    pub allow_replace: bool,
}

/// One part of a tool's settings, able to clean itself up and to check that
/// a queue can start with it.
pub trait SettingsPart {
    /// Clamp and repair values that came from the UI or an old state file.
    fn sanitize(&mut self, rules: &OutputRules);
    /// Problems that must be fixed before the queue starts.
    fn validate(&self, _rules: &OutputRules) -> Result<(), String> {
        Ok(())
    }
}

/// The tool-specific part of [`ToolSettings`].
pub trait ToolPart: SettingsPart {
    const OUTPUT: OutputRules;
}

impl SettingsPart for OutputSettings {
    fn sanitize(&mut self, rules: &OutputRules) {
        if self.output_mode == OutputMode::Replace && !rules.allow_replace {
            self.output_mode = OutputMode::Suffix;
        }
        self.suffix = self.suffix.replace(['/', '\\'], "");
        if self.suffix.is_empty() && self.output_mode == OutputMode::Suffix {
            self.suffix = rules.default_suffix.into();
        }
    }

    fn validate(&self, rules: &OutputRules) -> Result<(), String> {
        match self.output_mode {
            OutputMode::Folder => match &self.output_dir {
                None => Err("Choose an output folder first.".into()),
                Some(d) if !d.is_dir() => {
                    Err(format!("Output folder does not exist: {}", d.display()))
                }
                _ => Ok(()),
            },
            OutputMode::Replace if !rules.allow_replace => {
                Err("This tool can't replace the original file.".into())
            }
            _ => Ok(()),
        }
    }
}

impl SettingsPart for RunSettings {
    fn sanitize(&mut self, _: &OutputRules) {
        self.parallel_files = self.parallel_files.clamp(1, 64);
        self.max_retries = self.max_retries.min(10);
    }
}

impl<T: ToolPart> ToolSettings<T> {
    pub fn sanitized(mut self) -> Self {
        self.tool.sanitize(&T::OUTPUT);
        self.output.sanitize(&T::OUTPUT);
        self.run.sanitize(&T::OUTPUT);
        self
    }

    pub fn validate_for_start(&self) -> Result<(), String> {
        self.tool.validate(&T::OUTPUT)?;
        self.output.validate(&T::OUTPUT)?;
        self.run.validate(&T::OUTPUT)
    }
}

/// The OCR tool's settings.
pub type Settings = ToolSettings<OcrSettings>;

pub use crate::tools::ocr::{OcrMode, OcrSettings};

#[cfg(test)]
mod tests {
    use super::*;

    const NO_REPLACE: OutputRules = OutputRules {
        default_suffix: "",
        extension: "txt",
        allow_replace: false,
    };

    #[test]
    fn each_part_sanitizes_itself() {
        let mut s = Settings::default();
        s.run.parallel_files = 0;
        s.run.max_retries = 99;
        s.tool.optimize = 9;
        s.tool.languages = vec![" ".into()];
        s.output.suffix = "/".into();
        let s = s.sanitized();
        assert_eq!(s.run.parallel_files, 1);
        assert_eq!(s.run.max_retries, 10);
        assert_eq!(s.tool.optimize, 3);
        assert_eq!(s.tool.languages, vec!["eng".to_string()]);
        assert_eq!(s.output.suffix, "_ocr");
    }

    #[test]
    fn output_rules_forbid_replace() {
        let mut o = OutputSettings {
            output_mode: OutputMode::Replace,
            ..OutputSettings::default()
        };
        assert!(o.validate(&NO_REPLACE).is_err());
        assert!(o.validate(&OcrSettings::OUTPUT).is_ok());
        o.sanitize(&NO_REPLACE);
        assert_eq!(o.output_mode, OutputMode::Suffix);
    }

    #[test]
    fn folder_mode_needs_an_existing_folder() {
        let mut o = OutputSettings {
            output_mode: OutputMode::Folder,
            ..OutputSettings::default()
        };
        assert!(o.validate(&OcrSettings::OUTPUT).is_err());
        o.output_dir = Some(std::env::temp_dir());
        assert!(o.validate(&OcrSettings::OUTPUT).is_ok());
    }
}
