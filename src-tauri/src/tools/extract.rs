//! Extract text: one PDF in, one `.txt` out (pypdfium2, or pdfminer's layout
//! analysis).

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{ErrorKind, Job, OutputRules, SettingsPart, ToolPart, ToolSettings};
use crate::output::{self, OutputPlan, PlanError};
use crate::tool::{ExitOutcome, Tool, WorkerCode, WorkerExit, common_exit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextLayout {
    /// pdfium's text in content order: fast.
    Plain,
    /// pdfminer's layout analysis: keeps columns and tables, slower.
    Layout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageSeparator {
    /// `\f`, like pdftotext.
    Formfeed,
    /// `--- Page N ---`
    Marker,
    Blank,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEndings {
    Lf,
    Crlf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtractSettings {
    pub layout: TextLayout,
    pub page_separator: PageSeparator,
    pub line_endings: LineEndings,
    /// Join words hyphenated across line ends.
    pub dehyphenate: bool,
}

impl Default for ExtractSettings {
    fn default() -> Self {
        ExtractSettings {
            layout: TextLayout::Plain,
            page_separator: PageSeparator::Formfeed,
            line_endings: if cfg!(windows) {
                LineEndings::Crlf
            } else {
                LineEndings::Lf
            },
            dehyphenate: false,
        }
    }
}

impl SettingsPart for ExtractSettings {
    fn sanitize(&mut self, _: &OutputRules) {}
}

impl ToolPart for ExtractSettings {
    const OUTPUT: OutputRules = OutputRules {
        // `scan.pdf` -> `scan.txt`: the extension already tells them apart.
        default_suffix: "",
        extension: "txt",
        allow_replace: false,
    };
}

pub struct Extract;

impl Tool for Extract {
    const ID: &'static str = "extract";
    const NAME: &'static str = "text extraction";
    type Settings = ExtractSettings;

    fn plan(
        job: &Job,
        s: &ToolSettings<ExtractSettings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError> {
        output::plan(job, &s.output, &ExtractSettings::OUTPUT, false, taken)
    }

    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<ExtractSettings>) -> Value {
        json!({
            "input": job.input,
            "output": plan.partial_path(),
            "options": s.tool,
        })
    }

    fn stage_span(desc: &str) -> (f64, f64) {
        match desc {
            "Extract" => (0.0, 0.97),
            _ => (0.97, 0.99),
        }
    }

    fn map_exit(exit: &WorkerExit, _plan: &OutputPlan) -> ExitOutcome {
        let pages = |k: &str| {
            exit.extra
                .as_ref()
                .and_then(|e| e.get(k))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        match exit.code.and_then(WorkerCode::from_code) {
            Some(WorkerCode::NothingToDo) => ExitOutcome::Skipped {
                kind: ErrorKind::NoText,
                message: "No text layer — run Bulk OCR first".into(),
                extra: exit.extra.clone(),
            },
            Some(WorkerCode::Ok) => {
                let (without, total) = (pages("pagesWithoutText"), pages("pageCount"));
                ExitOutcome::Done {
                    message: (without > 0).then(|| {
                        format!("{without} of {total} pages have no text — OCR them to get it all")
                    }),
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
    use crate::model::{OutputMode, OutputSettings};

    #[test]
    fn output_is_a_txt_next_to_the_pdf_and_never_replaces_it() {
        let d = tempfile::tempdir().unwrap();
        let input = d.path().join("scan.pdf");
        std::fs::write(&input, b"%PDF").unwrap();
        let job = Job::new(1, input.clone(), d.path().to_path_buf(), 0);
        let s = Extract::default_settings();
        assert_eq!(s.output.suffix, "");
        let p = Extract::plan(&job, &s, &HashSet::new()).unwrap();
        assert_eq!(p.output, d.path().join("scan.txt"));

        let mut o = OutputSettings {
            output_mode: OutputMode::Replace,
            ..s.output.clone()
        };
        assert!(o.validate(&ExtractSettings::OUTPUT).is_err());
        o.sanitize(&ExtractSettings::OUTPUT);
        assert_eq!(o.output_mode, OutputMode::Suffix);
    }

    #[test]
    fn no_text_is_skipped_and_partial_text_is_flagged() {
        let p = OutputPlan {
            artifacts: vec![],
            partial_dir: None,
            output: PathBuf::new(),
            set_folder: None,
            replace_original: false,
        };
        let e = |code, extra| WorkerExit {
            code: Some(code),
            extra: Some(extra),
            ..WorkerExit::default()
        };
        assert!(matches!(
            Extract::map_exit(&e(6, json!({})), &p),
            ExitOutcome::Skipped {
                kind: ErrorKind::NoText,
                ..
            }
        ));
        let ExitOutcome::Done { message, .. } =
            Extract::map_exit(&e(0, json!({"pagesWithoutText": 3, "pageCount": 12})), &p)
        else {
            panic!()
        };
        assert!(message.unwrap().starts_with("3 of 12"));
    }
}
