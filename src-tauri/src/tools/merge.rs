//! Merge: an ordered group of PDFs in, one PDF out (pikepdf). A job is a
//! group (`job.inputs`); see `groups.rs` for how groups are made.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{ErrorKind, Job, OutputMode, OutputRules, SettingsPart, ToolPart, ToolSettings};
use crate::output::{self, OutputPlan, PlanError};
use crate::tool::{ExitOutcome, Grouping, Tool, WorkerCode, WorkerExit, common_exit};
use crate::tools::split::sanitize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeGrouping {
    /// Everything added goes into one list.
    Single,
    /// One merged file per added folder.
    PerFolder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeOrder {
    Name,
    Modified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeTitle {
    /// Keep the first file's document info.
    FirstFile,
    /// Title = the output's file name.
    OutputName,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MergeSettings {
    pub grouping: MergeGrouping,
    /// Bulk: one group per folder that directly holds PDFs.
    pub leaf_folders: bool,
    pub order: MergeOrder,
    /// A bookmark per source file, titled with its name.
    pub bookmarks: bool,
    /// Keep each source's own bookmarks, nested under its file bookmark.
    pub keep_outlines: bool,
    /// Blank page after odd-length files, for duplex printing.
    pub blank_after_odd: bool,
    pub title: MergeTitle,
}

impl Default for MergeSettings {
    fn default() -> Self {
        MergeSettings {
            grouping: MergeGrouping::Single,
            leaf_folders: false,
            order: MergeOrder::Name,
            bookmarks: true,
            keep_outlines: true,
            blank_after_odd: false,
            title: MergeTitle::FirstFile,
        }
    }
}

impl SettingsPart for MergeSettings {
    fn sanitize(&mut self, _: &OutputRules) {}
}

impl ToolPart for MergeSettings {
    const OUTPUT: OutputRules = OutputRules {
        default_suffix: "",
        extension: "pdf",
        allow_replace: false,
    };
}

/// Where a group's file goes unless the user chose a path: bulk groups as
/// `<folder>.pdf` next to their folder, a single merge as `Merged.pdf` next
/// to its first file; in output-folder mode, the same name in that folder
/// (mirroring subfolders of what was added).
pub fn default_output(job: &Job, s: &ToolSettings<MergeSettings>) -> Result<PathBuf, PlanError> {
    let name = format!(
        "{}.pdf",
        sanitize(job.name.as_deref().unwrap_or(crate::groups::SINGLE_NAME))
    );
    let beside = job
        .group_dir
        .as_deref()
        .and_then(Path::parent)
        .or_else(|| job.input.parent())
        .unwrap_or(Path::new(""))
        .to_path_buf();
    match s.output.output_mode {
        OutputMode::Folder => {
            let dir = s
                .output
                .output_dir
                .as_ref()
                .ok_or_else(|| PlanError::Other("No output folder selected".into()))?;
            let rel = beside.strip_prefix(&job.base_dir).unwrap_or(Path::new(""));
            Ok(dir.join(rel).join(name))
        }
        _ => Ok(beside.join(name)),
    }
}

pub struct Merge;

impl Tool for Merge {
    const ID: &'static str = "merge";
    const NAME: &'static str = "merging";
    type Settings = MergeSettings;

    fn grouping(s: &MergeSettings) -> Option<Grouping> {
        Some(Grouping {
            per_folder: s.grouping == MergeGrouping::PerFolder,
            leaf_folders: s.leaf_folders,
            by_modified: s.order == MergeOrder::Modified,
        })
    }

    fn plan(
        job: &Job,
        s: &ToolSettings<MergeSettings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError> {
        if job.inputs.is_empty() {
            return Err(PlanError::Other("No files in this group".into()));
        }
        if let Some(missing) = job.inputs.iter().find(|p| !p.is_file()) {
            let name = missing.file_name().unwrap_or_default().to_string_lossy();
            return Err(PlanError::Other(format!("Missing source: {name}")));
        }
        let desired = match &job.target {
            Some(t) => t.clone(),
            None => default_output(job, s)?,
        };
        if job.inputs.contains(&desired) {
            return Err(PlanError::Other(
                "The output would overwrite one of its sources".into(),
            ));
        }
        output::plan_file(job, desired, s.output.conflict, taken)
    }

    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<MergeSettings>) -> Value {
        let title = (s.tool.title == MergeTitle::OutputName).then(|| {
            plan.output
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        });
        json!({
            "inputs": job.inputs,
            "output": plan.partial_path(),
            "options": {
                "bookmarks": s.tool.bookmarks,
                "keepOutlines": s.tool.keep_outlines,
                "blankAfterOdd": s.tool.blank_after_odd,
                "title": title,
            },
        })
    }

    fn stage_span(desc: &str) -> (f64, f64) {
        match desc {
            "Merging" => (0.0, 0.85),
            _ => (0.85, 0.99),
        }
    }

    fn map_exit(exit: &WorkerExit, _plan: &OutputPlan) -> ExitOutcome {
        // A bad source fails the group; the worker's message names it.
        let failed = |kind, fallback: &str| ExitOutcome::Failed {
            retryable: false,
            kind,
            message: exit.detail_or(fallback),
        };
        match exit.code.and_then(WorkerCode::from_code) {
            Some(WorkerCode::Encrypted) => failed(ErrorKind::Encrypted, "A file is encrypted"),
            Some(WorkerCode::InvalidInput) => failed(ErrorKind::InvalidInput, "A file is invalid"),
            Some(WorkerCode::Ok) => {
                let get = |k: &str| {
                    exit.extra
                        .as_ref()
                        .and_then(|e| e.get(k))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                };
                let mut message = format!("{} files, {} pages", get("fileCount"), get("pageCount"));
                let renamed = get("fieldsRenamed");
                if renamed > 0 {
                    message.push_str(&format!(" · {renamed} form fields renamed"));
                }
                ExitOutcome::Done {
                    message: Some(message),
                    extra: exit.extra.clone(),
                }
            }
            _ => common_exit(exit, "Digitally signed"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(dir: &Path, name: &str, group_dir: Option<PathBuf>) -> Job {
        let mut j = Job::new(1, dir.join("a/1.pdf"), dir.to_path_buf(), 0);
        j.inputs = vec![dir.join("a/1.pdf"), dir.join("a/2.pdf")];
        j.name = Some(name.into());
        j.group_dir = group_dir;
        j
    }

    #[test]
    fn default_outputs() {
        let d = Path::new("/in");
        let s = Merge::default_settings();
        // Single merge: Merged.pdf next to the first file.
        assert_eq!(
            default_output(&group(d, "Merged", None), &s).unwrap(),
            PathBuf::from("/in/a/Merged.pdf")
        );
        // Bulk: <folder>.pdf next to the folder.
        assert_eq!(
            default_output(&group(d, "a", Some(d.join("a"))), &s).unwrap(),
            PathBuf::from("/in/a.pdf")
        );
        // Into an output folder.
        let mut s2 = s.clone();
        s2.output.output_mode = OutputMode::Folder;
        s2.output.output_dir = Some(PathBuf::from("/out"));
        let mut j = group(d, "jan", Some(d.join("2024/jan")));
        j.base_dir = PathBuf::from("/in");
        assert_eq!(
            default_output(&j, &s2).unwrap(),
            PathBuf::from("/out/2024/jan.pdf")
        );
    }

    #[test]
    fn plan_checks_sources_and_uses_the_chosen_path() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("a")).unwrap();
        let s = Merge::default_settings();
        let mut j = group(d.path(), "Merged", None);
        let err = Merge::plan(&j, &s, &HashSet::new()).unwrap_err();
        assert!(matches!(err, PlanError::Other(m) if m == "Missing source: 1.pdf"));
        std::fs::write(d.path().join("a/1.pdf"), "%PDF").unwrap();
        std::fs::write(d.path().join("a/2.pdf"), "%PDF").unwrap();
        j.target = Some(d.path().join("Book.pdf"));
        let p = Merge::plan(&j, &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("Book.pdf"));
        j.target = Some(d.path().join("a/2.pdf"));
        assert!(Merge::plan(&j, &s, &HashSet::new()).is_err());
        j.inputs.clear();
        assert!(Merge::plan(&j, &s, &HashSet::new()).is_err());
    }
}
