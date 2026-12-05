//! Split: one PDF in, N PDFs out.
//!
//! The parts are only known once the worker has opened the file (page count,
//! bookmarks), so planning happens in two steps: before launch the job only
//! reserves a hidden partial folder; the worker writes `0001.part`, … there
//! and reports each part's pages and title; [`Tool::finalize`] then names the
//! parts with the template, applies the conflict policy to the whole set and
//! the engine commits it all-or-nothing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{
    ErrorKind, Job, OutputMode, OutputRules, OutputSettings, SettingsPart, ToolPart, ToolSettings,
};
use crate::output::{self, OutputPlan, PlanError, SetSpec};
use crate::tool::{ExitOutcome, Tool, WorkerCode, WorkerExit, common_exit};

// ------------------------------------------------------------ ranges

/// One end of a range: a page number (1-based) or the last page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Bound {
    Page(u32),
    #[serde(serialize_with = "last")]
    Last,
}

fn last<S: serde::Serializer>(s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str("last")
}

/// One comma-separated item of a range list; each becomes one part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum RangeSpec {
    Span { start: Bound, end: Bound },
    Parity { parity: Parity },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Parity {
    Odd,
    Even,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeError(pub String);

impl std::fmt::Display for RangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn bound(tok: &str, item: &str) -> Result<Bound, RangeError> {
    let t = tok.trim();
    if t.eq_ignore_ascii_case("last") || t.eq_ignore_ascii_case("end") {
        return Ok(Bound::Last);
    }
    match t.parse::<u32>() {
        Ok(0) => Err(RangeError(format!("“{item}”: pages start at 1"))),
        Ok(n) => Ok(Bound::Page(n)),
        Err(_) => Err(RangeError(format!("“{item}” isn't a page range"))),
    }
}

/// Parse `1-3, 4-10, 11-, odd, even, last` (syntax only: the page count isn't
/// known until the worker opens the file, which clamps out-of-range pages).
pub fn parse_ranges(s: &str) -> Result<Vec<RangeSpec>, RangeError> {
    let mut out = Vec::new();
    for raw in s.split([',', ';']) {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        let spec = match item.to_ascii_lowercase().as_str() {
            "odd" => RangeSpec::Parity {
                parity: Parity::Odd,
            },
            "even" => RangeSpec::Parity {
                parity: Parity::Even,
            },
            _ => {
                // Accept hyphen, en dash and "to".
                let norm = item.replace(['–', '—'], "-").replace(" to ", "-");
                let (start, end) = match norm.split_once('-') {
                    None => {
                        let b = bound(&norm, item)?;
                        (b, b)
                    }
                    Some((a, b)) => {
                        let start = if a.trim().is_empty() {
                            Bound::Page(1)
                        } else {
                            bound(a, item)?
                        };
                        let end = if b.trim().is_empty() {
                            Bound::Last
                        } else {
                            bound(b, item)?
                        };
                        (start, end)
                    }
                };
                match (start, end) {
                    (Bound::Page(a), Bound::Page(b)) if a > b => {
                        return Err(RangeError(format!("“{item}” is backwards (try {b}-{a})")));
                    }
                    (Bound::Last, Bound::Page(_)) => {
                        return Err(RangeError(format!("“{item}” is backwards")));
                    }
                    _ => RangeSpec::Span { start, end },
                }
            }
        };
        out.push(spec);
    }
    if out.is_empty() {
        return Err(RangeError(
            "Enter at least one page range, e.g. 1-3, 4-".into(),
        ));
    }
    Ok(out)
}

// ------------------------------------------------------------ naming

/// One part as the worker reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Part {
    /// First and last page, 1-based.
    pub start: u32,
    pub end: u32,
    /// Bookmark title (bookmark mode).
    pub title: String,
}

const MAX_NAME: usize = 120;
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// A file name (without extension) valid on both Windows and macOS.
pub fn sanitize(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > MAX_NAME {
        s = s.chars().take(MAX_NAME).collect::<String>();
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&base.as_str()) {
        s.push('_');
    }
    // Hidden files and our own partial names are off limits too.
    if s.starts_with('.') {
        s = format!("_{}", &s[1..]);
    }
    if s.is_empty() { "part".into() } else { s }
}

/// File names for the parts: `{name}`, `{n}` (zero-padded to the part count,
/// at least 2 digits), `{start}`, `{end}`, `{title}`. Duplicates get ` (2)`…
pub fn part_names(template: &str, stem: &str, parts: &[Part]) -> Vec<String> {
    let width = parts.len().to_string().len().max(2);
    let mut seen: HashSet<String> = HashSet::new();
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let title = if p.title.trim().is_empty() {
                stem
            } else {
                p.title.trim()
            };
            let raw = template
                .replace("{name}", stem)
                .replace("{n}", &format!("{:0width$}", i + 1))
                .replace("{start}", &p.start.to_string())
                .replace("{end}", &p.end.to_string())
                .replace("{title}", title);
            let base = sanitize(&raw);
            let mut name = format!("{base}.pdf");
            let mut k = 2;
            while !seen.insert(name.to_lowercase()) {
                name = format!("{base} ({k}).pdf");
                k += 1;
            }
            name
        })
        .collect()
}

// ------------------------------------------------------------ settings

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    /// Every N pages.
    Every,
    /// One part per range.
    Ranges,
    /// Each page on its own.
    Pages,
    /// Each top-level bookmark starts a part.
    Bookmarks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SplitSettings {
    pub mode: SplitMode,
    pub every: u32,
    pub ranges: String,
    /// File name template; see [`part_names`].
    pub template: String,
    /// Put each file's parts in a folder named after it.
    pub folder_per_file: bool,
}

impl Default for SplitSettings {
    fn default() -> Self {
        SplitSettings {
            mode: SplitMode::Every,
            every: 1,
            ranges: String::new(),
            template: "{name}_{n}".into(),
            folder_per_file: false,
        }
    }
}

impl SettingsPart for SplitSettings {
    fn sanitize(&mut self, _: &OutputRules) {
        self.every = self.every.clamp(1, 100_000);
        if self.template.trim().is_empty() {
            self.template = SplitSettings::default().template;
        }
    }

    fn validate(&self, _: &OutputRules) -> Result<(), String> {
        if self.mode == SplitMode::Ranges {
            parse_ranges(&self.ranges).map_err(|e| e.0)?;
        }
        Ok(())
    }
}

impl ToolPart for SplitSettings {
    const OUTPUT: OutputRules = OutputRules {
        default_suffix: "",
        extension: "pdf",
        allow_replace: false,
    };
}

/// Folder the parts (or their folder) go into: next to the file, or under
/// the output folder mirroring the added folder's structure.
fn parent_dir(job: &Job, s: &OutputSettings) -> Result<PathBuf, PlanError> {
    let here = || job.input.parent().unwrap_or(Path::new("")).to_path_buf();
    match s.output_mode {
        OutputMode::Folder => {
            let dir = s
                .output_dir
                .as_ref()
                .ok_or_else(|| PlanError::Other("No output folder selected".into()))?;
            let rel = job
                .input
                .parent()
                .and_then(|p| p.strip_prefix(&job.base_dir).ok())
                .map(Path::to_path_buf)
                .unwrap_or_default();
            Ok(dir.join(rel))
        }
        _ => Ok(here()),
    }
}

fn stem(job: &Job) -> String {
    job.input
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

/// The worker's file for part `i` (0-based) inside the partial folder.
pub fn worker_file(dir: &Path, i: usize) -> PathBuf {
    dir.join(format!("{:04}.part", i + 1))
}

pub struct Split;

impl Tool for Split {
    const ID: &'static str = "split";
    const NAME: &'static str = "splitting";
    type Settings = SplitSettings;

    fn plan(
        job: &Job,
        s: &ToolSettings<SplitSettings>,
        _taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError> {
        Ok(output::plan_deferred_set(job, &parent_dir(job, &s.output)?))
    }

    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<SplitSettings>) -> Value {
        let ranges = match s.tool.mode {
            SplitMode::Ranges => json!(parse_ranges(&s.tool.ranges).unwrap_or_default()),
            _ => Value::Null,
        };
        json!({
            "input": job.input,
            "outputDir": plan.partial_dir,
            "options": {
                "mode": s.tool.mode,
                "every": s.tool.every,
                "ranges": ranges,
            },
        })
    }

    fn stage_span(desc: &str) -> (f64, f64) {
        match desc {
            "Reading" => (0.0, 0.03),
            _ => (0.03, 0.99),
        }
    }

    fn map_exit(exit: &WorkerExit, _plan: &OutputPlan) -> ExitOutcome {
        match exit.code.and_then(WorkerCode::from_code) {
            Some(WorkerCode::NothingToDo) => ExitOutcome::Skipped {
                kind: ErrorKind::NoBookmarks,
                message: "No bookmarks — choose another way to split".into(),
                extra: exit.extra.clone(),
            },
            Some(WorkerCode::Ok) => {
                let n = exit
                    .extra
                    .as_ref()
                    .and_then(|e| e.get("partCount"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                ExitOutcome::Done {
                    message: Some(format!("{n} part{}", if n == 1 { "" } else { "s" })),
                    extra: exit.extra.clone(),
                }
            }
            // Splitting never modifies the source; signed files are allowed.
            _ => common_exit(exit, "Digitally signed"),
        }
    }

    fn finalize(
        job: &Job,
        plan: &mut OutputPlan,
        exit: &WorkerExit,
        s: &ToolSettings<SplitSettings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<(), PlanError> {
        let parts: Vec<Part> = exit
            .extra
            .as_ref()
            .and_then(|e| e.get("parts"))
            .and_then(|p| serde_json::from_value(p.clone()).ok())
            .unwrap_or_default();
        let dir = plan
            .partial_dir
            .clone()
            .ok_or_else(|| PlanError::Other("no partial folder".into()))?;
        let stem = stem(job);
        let spec = SetSpec {
            parent: parent_dir(job, &s.output)?,
            folder: s.tool.folder_per_file.then(|| sanitize(&stem)),
            names: part_names(&s.tool.template, &stem, &parts),
        };
        let set = output::plan_set(job, &spec, s.output.conflict, taken)?;
        if set.partial_dir.as_ref() != Some(&dir) {
            return Err(PlanError::Other("partial folder moved".into()));
        }
        for (i, a) in set.artifacts.iter().enumerate() {
            std::fs::rename(worker_file(&dir, i), &a.partial_path)
                .map_err(|e| PlanError::Other(format!("part {} is missing: {e}", i + 1)))?;
        }
        *plan = set;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Bound::*;

    fn span(a: Bound, b: Bound) -> RangeSpec {
        RangeSpec::Span { start: a, end: b }
    }

    #[test]
    fn parses_ranges() {
        assert_eq!(
            parse_ranges(" 1-3, 4 - 10,11-, 7 ,last, -2").unwrap(),
            vec![
                span(Page(1), Page(3)),
                span(Page(4), Page(10)),
                span(Page(11), Last),
                span(Page(7), Page(7)),
                span(Last, Last),
                span(Page(1), Page(2)),
            ]
        );
        assert_eq!(
            parse_ranges("odd; EVEN, 2–4, 5 to 6").unwrap(),
            vec![
                RangeSpec::Parity {
                    parity: Parity::Odd
                },
                RangeSpec::Parity {
                    parity: Parity::Even
                },
                span(Page(2), Page(4)),
                span(Page(5), Page(6)),
            ]
        );
        // Overlap is allowed (the worker warns).
        assert_eq!(parse_ranges("1-5,3-8").unwrap().len(), 2);
    }

    #[test]
    fn rejects_bad_ranges() {
        for bad in ["", " , ", "0-3", "5-2", "a-b", "1-2-3", "last-3", "1,x"] {
            assert!(parse_ranges(bad).is_err(), "{bad:?} should fail");
        }
        assert!(parse_ranges("5-2").unwrap_err().0.contains("2-5"));
    }

    #[test]
    fn ranges_go_to_the_worker_as_json() {
        let v = json!(parse_ranges("1-3, 11-, odd").unwrap());
        assert_eq!(
            v,
            json!([{"start": 1, "end": 3}, {"start": 11, "end": "last"}, {"parity": "odd"}])
        );
    }

    #[test]
    fn sanitizes_names_for_both_systems() {
        assert_eq!(sanitize("a<b>:c\"d/e\\f|g?h*"), "a_b__c_d_e_f_g_h_");
        assert_eq!(sanitize("  Chapter 1. "), "Chapter 1");
        assert_eq!(sanitize("con"), "con_");
        assert_eq!(sanitize("LPT1.notes"), "LPT1.notes_");
        assert_eq!(sanitize(".hidden"), "_hidden");
        assert_eq!(sanitize("..."), "part");
        assert_eq!(sanitize("tab\there"), "tab_here");
        assert_eq!(sanitize(&"é".repeat(300)).chars().count(), 120);
        assert_eq!(sanitize("नमस्ते"), "नमस्ते");
    }

    #[test]
    fn names_parts_from_the_template() {
        let p = |start, end, title: &str| Part {
            start,
            end,
            title: title.into(),
        };
        let parts: Vec<Part> = (1..=7).map(|i| p(i, i, "")).collect();
        let names = part_names("{name}_{n}", "invoice", &parts);
        assert_eq!(names[0], "invoice_01.pdf");
        assert_eq!(names[6], "invoice_07.pdf");
        let many: Vec<Part> = (1..=120).map(|i| p(i, i, "")).collect();
        assert_eq!(part_names("{n}", "x", &many)[0], "001.pdf");

        let parts = vec![
            p(1, 2, ""),
            p(3, 9, "Résumé: “2024”"),
            p(10, 12, "Résumé: “2024”"),
        ];
        assert_eq!(
            part_names("{n} {title} ({start}-{end})", "doc", &parts),
            vec![
                "01 doc (1-2).pdf",
                "02 Résumé_ “2024” (3-9).pdf",
                "03 Résumé_ “2024” (10-12).pdf"
            ]
        );
        // Same name twice: numbered, case-insensitively.
        assert_eq!(
            part_names("{title}", "doc", &[p(1, 1, "Intro"), p(2, 2, "INTRO")]),
            vec!["Intro.pdf", "INTRO (2).pdf"]
        );
    }
}
