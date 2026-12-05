//! Where does each job's output go, and how is it committed safely.
//!
//! Workers always write to hidden partial files: one `.name.<id>.bpt-partial.ext`
//! next to a single output, or a hidden `.name.<id>.bpt-partial/` folder for
//! a set of outputs (Split). Only a fully successful run is renamed into
//! place, so a crash, kill or power loss never leaves a truncated file under
//! a real name. A set is committed all-or-nothing: if one rename fails, the
//! ones already done are rolled back.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{ConflictPolicy, Job, OutputMode, OutputRules, OutputSettings};

pub const PARTIAL_MARKER: &str = ".bpt-partial";

/// One file a job writes.
#[derive(Debug, Clone, PartialEq)]
pub struct Artifact {
    pub final_path: PathBuf,
    pub partial_path: PathBuf,
    /// Committed only if the worker wrote it (OCR's `.txt` sidecar).
    pub optional: bool,
}

#[derive(Debug, Clone)]
pub struct OutputPlan {
    pub artifacts: Vec<Artifact>,
    /// Hidden folder the worker writes a set of outputs into.
    pub partial_dir: Option<PathBuf>,
    /// What the job row shows: the file, or the parts folder of a set.
    pub output: PathBuf,
    /// A folder created to hold the set (removed again on rollback).
    pub set_folder: Option<PathBuf>,
    pub replace_original: bool,
}

#[derive(Debug)]
pub enum PlanError {
    /// Output already exists and the policy says skip.
    Exists(PathBuf),
    Other(String),
}

fn with_ext(p: &Path, ext: &str) -> PathBuf {
    p.with_extension(ext)
}

fn partial_for(final_path: &Path, job_id: u64, ext: &str) -> PathBuf {
    let stem = final_path.file_stem().unwrap_or_default().to_string_lossy();
    final_path.with_file_name(format!(".{stem}.{job_id}{PARTIAL_MARKER}.{ext}"))
}

/// Our own partial output, or anything inside a partial folder.
pub fn is_partial_file(p: &Path) -> bool {
    p.components()
        .any(|c| c.as_os_str().to_string_lossy().contains(PARTIAL_MARKER))
}

fn stem_of(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default()
}

/// `name (n).ext`
fn numbered(p: &Path, n: u32) -> PathBuf {
    p.with_file_name(format!("{} ({n}){}", stem_of(p), ext_of(p)))
}

fn desired_path(job: &Job, s: &OutputSettings, rules: &OutputRules) -> Result<PathBuf, PlanError> {
    let input = &job.input;
    let ext = rules.extension;
    let stem = input
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let suffixed = |suffix: &str| input.with_file_name(format!("{stem}{suffix}.{ext}"));
    match s.output_mode {
        OutputMode::Replace => Ok(input.clone()),
        OutputMode::Suffix => Ok(suffixed(&s.suffix)),
        OutputMode::Folder => {
            let dir = s
                .output_dir
                .as_ref()
                .ok_or_else(|| PlanError::Other("No output folder selected".into()))?;
            let rel = input
                .strip_prefix(&job.base_dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| PathBuf::from(input.file_name().unwrap_or_default()));
            let out = dir.join(rel).with_extension(ext);
            if out == *input {
                // Output folder == source folder: don't clobber the original.
                let suffix = if s.suffix.is_empty() {
                    rules.default_suffix
                } else {
                    &s.suffix
                };
                return Ok(suffixed(if suffix.is_empty() { "_out" } else { suffix }));
            }
            Ok(out)
        }
    }
}

/// `desired`, or where it may go under the conflict policy.
fn free_path(
    job: &Job,
    desired: PathBuf,
    conflict: ConflictPolicy,
    ext: &str,
    taken: &HashSet<PathBuf>,
) -> Result<PathBuf, PlanError> {
    let busy = |p: &Path| taken.contains(p) || p.exists() || *p == job.input;
    if !busy(&desired) {
        return Ok(desired);
    }
    match conflict {
        ConflictPolicy::Overwrite if !taken.contains(&desired) && desired != job.input => {
            Ok(desired)
        }
        ConflictPolicy::Skip if !taken.contains(&desired) => Err(PlanError::Exists(desired)),
        _ => {
            let stem = stem_of(&desired);
            (1..10_000)
                .map(|n| desired.with_file_name(format!("{stem} ({n}).{ext}")))
                .find(|p| !busy(p))
                .ok_or_else(|| PlanError::Other("Could not find a free output name".into()))
        }
    }
}

/// Plan one output file at a path the tool chose (Merge), under the
/// conflict policy.
pub fn plan_file(
    job: &Job,
    desired: PathBuf,
    conflict: ConflictPolicy,
    taken: &HashSet<PathBuf>,
) -> Result<OutputPlan, PlanError> {
    let ext = desired
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "pdf".into());
    let final_path = free_path(job, desired, conflict, &ext, taken)?;
    Ok(OutputPlan {
        artifacts: vec![Artifact {
            partial_path: partial_for(&final_path, job.id, &ext),
            final_path: final_path.clone(),
            optional: false,
        }],
        partial_dir: None,
        output: final_path,
        set_folder: None,
        replace_original: false,
    })
}

/// Plan a single output file (plus an optional `.txt` sidecar).
///
/// `taken` contains outputs reserved by jobs currently running, so two inputs
/// that map to the same name never race each other.
pub fn plan(
    job: &Job,
    s: &OutputSettings,
    rules: &OutputRules,
    sidecar: bool,
    taken: &HashSet<PathBuf>,
) -> Result<OutputPlan, PlanError> {
    let desired = desired_path(job, s, rules)?;
    let ext = rules.extension;
    let replace_original = s.output_mode == OutputMode::Replace;

    let final_path = if replace_original {
        desired
    } else {
        free_path(job, desired, s.conflict, ext, taken)?
    };

    let mut artifacts = vec![Artifact {
        partial_path: partial_for(&final_path, job.id, ext),
        final_path: final_path.clone(),
        optional: false,
    }];
    if sidecar {
        artifacts.push(Artifact {
            final_path: with_ext(&final_path, "txt"),
            partial_path: partial_for(&final_path, job.id, "txt"),
            optional: true,
        });
    }
    Ok(OutputPlan {
        artifacts,
        partial_dir: None,
        output: final_path,
        set_folder: None,
        replace_original,
    })
}

/// Where a set of outputs (Split's parts) goes.
#[derive(Debug, Clone)]
pub struct SetSpec {
    /// Folder the outputs (or their own folder) go into.
    pub parent: PathBuf,
    /// Put the outputs in a new folder of this name inside `parent`.
    pub folder: Option<String>,
    /// File names, extension included.
    pub names: Vec<String>,
}

/// Plan a set of outputs. The conflict policy applies to the set as a whole:
/// *Skip* skips if any target exists, *Rename* numbers the whole set (or its
/// folder) so the names keep matching, *Overwrite* replaces them.
pub fn plan_set(
    job: &Job,
    spec: &SetSpec,
    conflict: ConflictPolicy,
    taken: &HashSet<PathBuf>,
) -> Result<OutputPlan, PlanError> {
    if spec.names.is_empty() {
        return Err(PlanError::Other("Nothing to write".into()));
    }
    let busy = |p: &Path| taken.contains(p) || p.exists() || *p == job.input;
    // (folder, files) for attempt n (0 = the names as given).
    let layout = |n: u32| -> (Option<PathBuf>, Vec<PathBuf>) {
        match &spec.folder {
            Some(f) => {
                let mut dir = spec.parent.join(f);
                if n > 0 {
                    dir = numbered(&dir, n);
                }
                let files = spec.names.iter().map(|name| dir.join(name)).collect();
                (Some(dir), files)
            }
            None => {
                let files = spec
                    .names
                    .iter()
                    .map(|name| {
                        let p = spec.parent.join(name);
                        if n > 0 { numbered(&p, n) } else { p }
                    })
                    .collect();
                (None, files)
            }
        }
    };
    let set_busy = |(dir, files): &(Option<PathBuf>, Vec<PathBuf>)| {
        files.iter().any(|f| busy(f)) || dir.as_ref().is_some_and(|d| taken.contains(d))
    };
    let first = layout(0);
    let (folder, files) = if !set_busy(&first) {
        first
    } else {
        let reserved = first.1.iter().any(|f| taken.contains(f) || *f == job.input)
            || first.0.as_ref().is_some_and(|d| taken.contains(d));
        match conflict {
            ConflictPolicy::Overwrite if !reserved => first,
            ConflictPolicy::Skip if !reserved => {
                let hit = first.1.iter().find(|f| f.exists()).cloned();
                return Err(PlanError::Exists(hit.unwrap_or_else(|| first.1[0].clone())));
            }
            _ => (1..10_000)
                .map(layout)
                .find(|l| !set_busy(l))
                .ok_or_else(|| PlanError::Other("Could not find free output names".into()))?,
        }
    };

    let partial_dir = set_partial_dir(job, &spec.parent);
    let artifacts = files
        .iter()
        .map(|f| Artifact {
            final_path: f.clone(),
            partial_path: partial_dir.join(f.file_name().unwrap_or_default()),
            optional: false,
        })
        .collect();
    let output = folder.clone().unwrap_or_else(|| files[0].clone());
    let set_folder = folder.filter(|d| !d.exists());
    Ok(OutputPlan {
        output,
        artifacts,
        partial_dir: Some(partial_dir),
        set_folder,
        replace_original: false,
    })
}

/// A set whose names are only known after the worker ran (see
/// `Tool::finalize`): reserves just the partial folder that [`plan_set`] will
/// use for the same job and parent.
pub fn plan_deferred_set(job: &Job, parent: &Path) -> OutputPlan {
    OutputPlan {
        artifacts: Vec::new(),
        partial_dir: Some(set_partial_dir(job, parent)),
        output: parent.to_path_buf(),
        set_folder: None,
        replace_original: false,
    }
}

fn set_partial_dir(job: &Job, parent: &Path) -> PathBuf {
    parent.join(format!(
        ".{}.{}{PARTIAL_MARKER}",
        stem_of(&job.input),
        job.id
    ))
}

impl OutputPlan {
    /// The main output's partial file (what a one-file worker writes).
    pub fn partial_path(&self) -> &Path {
        &self.artifacts[0].partial_path
    }

    /// Final paths no other running job may pick.
    pub fn reserved(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self
            .artifacts
            .iter()
            .map(|a| a.final_path.clone())
            .collect();
        v.extend(self.set_folder.clone());
        v
    }

    /// Everything to delete if the app dies mid-run.
    pub fn partials(&self) -> Vec<PathBuf> {
        match &self.partial_dir {
            Some(d) => vec![d.clone()],
            None => self
                .artifacts
                .iter()
                .map(|a| a.partial_path.clone())
                .collect(),
        }
    }

    pub fn prepare(&self) -> std::io::Result<()> {
        self.discard();
        match &self.partial_dir {
            Some(d) => fs::create_dir_all(d)?,
            None => {
                for a in &self.artifacts {
                    if let Some(parent) = a.partial_path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn discard(&self) {
        for p in self.partials() {
            remove_any(&p);
        }
    }

    /// Size of everything committed.
    pub fn output_size(&self) -> Option<u64> {
        let sizes: Vec<u64> = self
            .artifacts
            .iter()
            .filter(|a| !a.optional)
            .filter_map(|a| fs::metadata(&a.final_path).ok().map(|m| m.len()))
            .collect();
        (!sizes.is_empty()).then(|| sizes.iter().sum())
    }

    /// Move the finished partials into place, all or nothing. Returns a note
    /// to log if something unusual happened (e.g. original kept instead of
    /// trashed).
    pub fn commit(&self, input: &Path) -> Result<Option<String>, String> {
        for a in self.artifacts.iter().filter(|a| !a.optional) {
            let meta = fs::metadata(&a.partial_path).map_err(|e| {
                format!("the worker reported success but its output is missing: {e}")
            })?;
            if meta.len() == 0 {
                return Err("the worker produced an empty file".into());
            }
        }
        let mut note = None;
        if self.replace_original
            && input.exists()
            && let Err(e) = move_to_trash(input)
        {
            // Never destroy the original: keep it next to the output instead.
            let stem = input.file_stem().unwrap_or_default().to_string_lossy();
            let backup = (0..1000)
                .map(|n| {
                    let suffix = if n == 0 {
                        String::new()
                    } else {
                        format!(" ({n})")
                    };
                    input.with_file_name(format!("{stem}.original{suffix}.pdf"))
                })
                .find(|p| !p.exists())
                .ok_or("Could not back up original")?;
            fs::rename(input, &backup).map_err(|e2: std::io::Error| {
                format!("Could not move original to Trash ({e}) or back it up ({e2})")
            })?;
            note = Some(format!(
                "Trash unavailable ({e}); original kept as {}",
                backup.file_name().unwrap_or_default().to_string_lossy()
            ));
        }

        if let Some(d) = &self.set_folder {
            fs::create_dir_all(d).map_err(|e| format!("Could not create output folder: {e}"))?;
        }
        // (artifact, file it replaced, moved aside) for rollback.
        let mut moved: Vec<(&Artifact, Option<PathBuf>)> = Vec::new();
        let mut result = Ok(());
        for (i, a) in self.artifacts.iter().enumerate() {
            if a.optional && !a.partial_path.exists() {
                continue;
            }
            // Keep a file we overwrite until the whole set is in place.
            let aside = (self.artifacts.len() > 1 && a.final_path.exists()).then(|| {
                a.partial_path
                    .with_file_name(format!(".replaced.{i}{PARTIAL_MARKER}"))
            });
            if let Some(b) = &aside
                && let Err(e) = fs::rename(&a.final_path, b)
            {
                result = Err(format!("Could not replace {}: {e}", a.final_path.display()));
                break;
            }
            if let Some(parent) = a.final_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::rename(&a.partial_path, &a.final_path) {
                Ok(()) => moved.push((a, aside)),
                Err(e) => {
                    if let Some(b) = &aside {
                        let _ = fs::rename(b, &a.final_path);
                    }
                    if a.optional {
                        continue;
                    }
                    result = Err(format!("Could not move output into place: {e}"));
                    break;
                }
            }
        }

        if let Err(e) = result {
            for (a, aside) in moved.into_iter().rev() {
                let _ = fs::rename(&a.final_path, &a.partial_path);
                if let Some(b) = aside {
                    let _ = fs::rename(b, &a.final_path);
                }
            }
            if let Some(d) = &self.set_folder {
                let _ = fs::remove_dir(d);
            }
            return Err(e);
        }
        if let Some(d) = &self.partial_dir {
            let _ = fs::remove_dir_all(d);
        }
        Ok(note)
    }
}

fn remove_any(p: &Path) {
    if p.is_dir() {
        let _ = fs::remove_dir_all(p);
    } else {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::model::{Settings, ToolPart};
    use crate::tools::ocr::OcrSettings;

    fn job(input: &Path, base: &Path) -> Job {
        Job::new(7, input.to_path_buf(), base.to_path_buf(), 0)
    }

    fn plan(job: &Job, s: &Settings, taken: &HashSet<PathBuf>) -> Result<OutputPlan, PlanError> {
        super::plan(job, &s.output, &OcrSettings::OUTPUT, s.tool.sidecar, taken)
    }

    #[test]
    fn suffix_mode_and_rename_on_conflict() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("scan.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let s = Settings::default();
        let p = plan(&job(&input, d.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("scan_ocr.pdf"));
        assert_eq!(
            p.partial_path(),
            d.path().join(".scan_ocr.7.bpt-partial.pdf")
        );

        fs::write(d.path().join("scan_ocr.pdf"), b"x").unwrap();
        let p = plan(&job(&input, d.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("scan_ocr (1).pdf"));

        let mut taken = HashSet::new();
        taken.insert(d.path().join("scan_ocr (1).pdf"));
        let p = plan(&job(&input, d.path()), &s, &taken).unwrap();
        assert_eq!(p.output, d.path().join("scan_ocr (2).pdf"));
    }

    #[test]
    fn skip_and_overwrite_policies() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.pdf");
        fs::write(&input, b"%PDF").unwrap();
        fs::write(d.path().join("a_ocr.pdf"), b"x").unwrap();
        let mut s = Settings::default();
        s.output.conflict = ConflictPolicy::Skip;
        assert!(matches!(
            plan(&job(&input, d.path()), &s, &HashSet::new()),
            Err(PlanError::Exists(_))
        ));
        s.output.conflict = ConflictPolicy::Overwrite;
        let p = plan(&job(&input, d.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("a_ocr.pdf"));
    }

    #[test]
    fn folder_mode_mirrors_structure() {
        let src = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let sub = src.path().join("scans/2024");
        fs::create_dir_all(&sub).unwrap();
        let input = sub.join("x.PDF");
        fs::write(&input, b"%PDF").unwrap();
        let mut s = Settings::default();
        s.output.output_mode = OutputMode::Folder;
        s.output.output_dir = Some(out.path().to_path_buf());
        let p = plan(&job(&input, src.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, out.path().join("scans/2024/x.pdf"));
    }

    #[test]
    fn folder_mode_same_as_source_never_clobbers() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let mut s = Settings::default();
        s.output.output_mode = OutputMode::Folder;
        s.output.output_dir = Some(d.path().to_path_buf());
        let p = plan(&job(&input, d.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("a_ocr.pdf"));
    }

    #[test]
    fn commit_moves_partial_into_place() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let p = plan(
            &job(&input, d.path()),
            &Settings::default(),
            &HashSet::new(),
        )
        .unwrap();
        p.prepare().unwrap();
        fs::write(p.partial_path(), b"%PDF-ocr").unwrap();
        p.commit(&input).unwrap();
        assert_eq!(fs::read(&p.output).unwrap(), b"%PDF-ocr");
        assert!(!p.partial_path().exists());
        assert!(input.exists());
    }

    #[test]
    fn commit_rejects_missing_or_empty_output() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let p = plan(
            &job(&input, d.path()),
            &Settings::default(),
            &HashSet::new(),
        )
        .unwrap();
        assert!(p.commit(&input).is_err());
        fs::write(p.partial_path(), b"").unwrap();
        assert!(p.commit(&input).is_err());
        assert!(!p.output.exists());
    }

    fn set(parent: &Path, folder: Option<&str>, n: usize) -> SetSpec {
        SetSpec {
            parent: parent.to_path_buf(),
            folder: folder.map(str::to_string),
            names: (1..=n).map(|i| format!("doc_{i}.pdf")).collect(),
        }
    }

    fn write_partials(p: &OutputPlan) {
        p.prepare().unwrap();
        for a in &p.artifacts {
            fs::write(&a.partial_path, a.final_path.to_string_lossy().as_bytes()).unwrap();
        }
    }

    #[test]
    fn set_commit_moves_every_part() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("doc.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let p = plan_set(
            &job(&input, d.path()),
            &set(d.path(), Some("doc"), 3),
            ConflictPolicy::Rename,
            &HashSet::new(),
        )
        .unwrap();
        assert_eq!(p.output, d.path().join("doc"));
        let pd = p.partial_dir.clone().unwrap();
        assert!(is_partial_file(&pd) && is_partial_file(&pd.join("doc_1.pdf")));
        write_partials(&p);
        assert!(
            !d.path().join("doc").exists(),
            "no visible folder before commit"
        );
        p.commit(&input).unwrap();
        for i in 1..=3 {
            assert!(d.path().join(format!("doc/doc_{i}.pdf")).is_file());
        }
        assert!(!pd.exists(), "partial dir removed");
        assert!(input.exists());
    }

    #[test]
    fn set_conflict_policies_apply_to_the_whole_set() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("doc.pdf");
        fs::write(&input, b"%PDF").unwrap();
        fs::write(d.path().join("doc_2.pdf"), b"old").unwrap();
        let j = job(&input, d.path());
        let none = HashSet::new();
        // Skip: one existing part skips the set.
        assert!(matches!(
            plan_set(&j, &set(d.path(), None, 3), ConflictPolicy::Skip, &none),
            Err(PlanError::Exists(p)) if p == d.path().join("doc_2.pdf")
        ));
        // Rename: every part gets the same number.
        let p = plan_set(&j, &set(d.path(), None, 3), ConflictPolicy::Rename, &none).unwrap();
        let names: Vec<String> = p
            .artifacts
            .iter()
            .map(|a| {
                a.final_path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_string()
            })
            .collect();
        assert_eq!(names, ["doc_1 (1).pdf", "doc_2 (1).pdf", "doc_3 (1).pdf"]);
        // Rename with a folder: the folder is numbered instead.
        fs::create_dir(d.path().join("doc")).unwrap();
        fs::write(d.path().join("doc/doc_1.pdf"), b"old").unwrap();
        let p = plan_set(
            &j,
            &set(d.path(), Some("doc"), 2),
            ConflictPolicy::Rename,
            &none,
        )
        .unwrap();
        assert_eq!(p.output, d.path().join("doc (1)"));
        // Overwrite: same names, and the old file is replaced on commit.
        let p = plan_set(
            &j,
            &set(d.path(), None, 3),
            ConflictPolicy::Overwrite,
            &none,
        )
        .unwrap();
        assert_eq!(p.artifacts[1].final_path, d.path().join("doc_2.pdf"));
        write_partials(&p);
        p.commit(&input).unwrap();
        assert_ne!(fs::read(d.path().join("doc_2.pdf")).unwrap(), b"old");
        // Names reserved by a running job are never reused, whatever the policy.
        let taken: HashSet<PathBuf> = [d.path().join("x_1.pdf")].into();
        let s = SetSpec {
            names: vec!["x_1.pdf".into()],
            ..set(d.path(), None, 0)
        };
        let p = plan_set(&j, &s, ConflictPolicy::Overwrite, &taken).unwrap();
        assert_eq!(p.artifacts[0].final_path, d.path().join("x_1 (1).pdf"));
    }

    #[test]
    fn set_commit_rolls_back_when_a_part_fails() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("doc.pdf");
        fs::write(&input, b"%PDF").unwrap();
        fs::write(d.path().join("doc_1.pdf"), b"old").unwrap();
        let mut p = plan_set(
            &job(&input, d.path()),
            &set(d.path(), None, 3),
            ConflictPolicy::Overwrite,
            &HashSet::new(),
        )
        .unwrap();
        write_partials(&p);
        // Part 3 can't be moved: its folder is a file.
        fs::write(d.path().join("blocker"), b"x").unwrap();
        p.artifacts[2].final_path = d.path().join("blocker/doc_3.pdf");
        assert!(p.commit(&input).is_err());
        assert_eq!(
            fs::read(d.path().join("doc_1.pdf")).unwrap(),
            b"old",
            "overwritten part restored"
        );
        assert!(
            !d.path().join("doc_2.pdf").exists(),
            "committed part rolled back"
        );
        assert!(
            p.artifacts.iter().all(|a| a.partial_path.exists()),
            "partials kept for discard"
        );
        p.discard();
        assert!(!p.partial_dir.unwrap().exists());
    }

    #[test]
    fn set_rollback_removes_the_folder_it_created() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("doc.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let p = plan_set(
            &job(&input, d.path()),
            &set(d.path(), Some("doc"), 2),
            ConflictPolicy::Rename,
            &HashSet::new(),
        )
        .unwrap();
        write_partials(&p);
        fs::remove_file(&p.artifacts[1].partial_path).unwrap();
        assert!(p.commit(&input).is_err(), "a missing part fails the set");
        assert!(!d.path().join("doc").exists());
    }

    #[test]
    fn crash_leftovers_are_recognised() {
        assert!(is_partial_file(Path::new("/x/.a_ocr.3.bpt-partial.pdf")));
        assert!(is_partial_file(Path::new(
            "/x/.doc.3.bpt-partial/doc_1.pdf"
        )));
        assert!(!is_partial_file(Path::new("/x/doc_1.pdf")));
    }

    #[test]
    fn sidecar_is_optional() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("a.pdf");
        fs::write(&input, b"%PDF").unwrap();
        let mut s = Settings::default();
        s.tool.sidecar = true;
        let p = plan(&job(&input, d.path()), &s, &HashSet::new()).unwrap();
        assert_eq!(p.artifacts.len(), 2);
        p.prepare().unwrap();
        fs::write(p.partial_path(), b"%PDF-ocr").unwrap();
        p.commit(&input).unwrap();
        assert!(!d.path().join("a_ocr.txt").exists());
    }
}

/// The system Trash, or `$BPT_TRASH_DIR` when set (tests: the real Trash
/// goes through Finder on macOS, which is slow and touches the user's Trash).
fn move_to_trash(path: &Path) -> Result<(), String> {
    if let Some(dir) = std::env::var_os("BPT_TRASH_DIR") {
        let dir = PathBuf::from(dir);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!(
            "{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        return fs::rename(path, dir.join(name)).map_err(|e| e.to_string());
    }
    trash::delete(path).map_err(|e| e.to_string())
}
