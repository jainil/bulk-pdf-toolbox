//! Bulk OCR: make scanned PDFs searchable with ocrmypdf.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{
    ErrorKind, Job, OutputRules, SettingsPart, ToolPart, ToolSettings, default_parallel,
};
use crate::output::{self, OutputPlan, PlanError};
use crate::tool::{ExitOutcome, Tool, WorkerExit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrMode {
    /// Error on pages that already have text (ocrmypdf default).
    Default,
    /// OCR only pages without text.
    Skip,
    /// Replace existing OCR text layers.
    Redo,
    /// Rasterize everything and OCR again.
    Force,
}

/// OCR-only options.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OcrSettings {
    pub languages: Vec<String>,
    pub mode: OcrMode,
    /// auto | pdfa | pdf
    pub output_type: String,
    pub optimize: u8,
    pub deskew: bool,
    pub rotate_pages: bool,
    pub sidecar: bool,
    /// OCR digitally signed PDFs anyway, invalidating their signatures.
    pub invalidate_signatures: bool,
    pub jobs_per_file: u32,
}

impl Default for OcrSettings {
    fn default() -> Self {
        OcrSettings {
            languages: vec!["eng".into()],
            mode: OcrMode::Skip,
            output_type: "auto".into(),
            optimize: 1,
            deskew: false,
            rotate_pages: false,
            sidecar: false,
            invalidate_signatures: false,
            jobs_per_file: default_parallel().1,
        }
    }
}

impl SettingsPart for OcrSettings {
    fn sanitize(&mut self, _: &OutputRules) {
        self.jobs_per_file = self.jobs_per_file.clamp(1, 64);
        self.optimize = self.optimize.min(3);
        if !matches!(self.output_type.as_str(), "auto" | "pdfa" | "pdf") {
            self.output_type = "auto".into();
        }
        self.languages.retain(|l| !l.trim().is_empty());
        if self.languages.is_empty() {
            self.languages.push("eng".into());
        }
    }
}

impl ToolPart for OcrSettings {
    const OUTPUT: OutputRules = OutputRules {
        default_suffix: "_ocr",
        extension: "pdf",
        allow_replace: true,
    };
}

impl OcrSettings {
    /// Keyword arguments for `ocrmypdf.ocr()`.
    pub fn ocrmypdf_options(&self, sidecar: Option<&std::path::Path>) -> Value {
        let mode = match self.mode {
            OcrMode::Default => "default",
            OcrMode::Skip => "skip",
            OcrMode::Redo => "redo",
            OcrMode::Force => "force",
        };
        let mut o = json!({
            "language": self.languages,
            "mode": mode,
            "output_type": self.output_type,
            "optimize": self.optimize,
            "jobs": self.jobs_per_file,
            "rotate_pages": self.rotate_pages,
            // Ghostscript is not shipped: rasterize with pdfium and build
            // PDF/A with pikepdf. Auto falls back to a plain PDF when the
            // result can't be validated; strict PDF/A reports a failure.
            "rasterizer": "pypdfium",
            "pdfa_backend": "internal",
        });
        // ocrmypdf rejects --deskew together with --redo-ocr.
        if self.deskew && self.mode != OcrMode::Redo {
            o["deskew"] = json!(true);
        }
        if self.invalidate_signatures {
            o["invalidate_digital_signatures"] = json!(true);
        }
        if let Some(s) = sidecar {
            o["sidecar"] = json!(s);
        }
        o
    }
}

pub struct Ocr;

impl Tool for Ocr {
    const ID: &'static str = "ocr";
    const NAME: &'static str = "OCR";
    type Settings = OcrSettings;

    fn plan(
        job: &Job,
        s: &ToolSettings<OcrSettings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError> {
        output::plan(job, &s.output, &OcrSettings::OUTPUT, s.tool.sidecar, taken)
    }

    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<OcrSettings>) -> Value {
        json!({
            "input": job.input,
            "output": plan.partial_path(),
            "options": s.tool.ocrmypdf_options(
                plan.artifacts.get(1).map(|a| a.partial_path.as_path())
            ),
        })
    }

    /// Map ocrmypdf stage progress onto one overall 0..1 bar.
    fn stage_span(desc: &str) -> (f64, f64) {
        match desc {
            "Scanning contents" => (0.0, 0.08),
            "OCR" | "Image processing" | "hOCR" => (0.08, 0.85),
            "Grafting hOCR to PDF" => (0.85, 0.9),
            _ => (0.9, 0.99),
        }
    }

    /// ocrmypdf's exit codes, plus the worker's own 20 (signed input).
    fn map_exit(exit: &WorkerExit, plan: &OutputPlan) -> ExitOutcome {
        use ExitOutcome::*;
        let failed = |retryable, kind, message| Failed {
            retryable,
            kind,
            message,
        };
        match exit.code {
            // Strict PDF/A with the internal backend exits 10 without
            // writing anything; without a partial file it is a failure.
            Some(10) if !plan.partial_path().is_file() => failed(
                false,
                ErrorKind::Other,
                "Can't be made into valid PDF/A — choose Auto or Plain PDF format".into(),
            ),
            Some(10) => Done {
                message: Some("Saved as regular PDF (PDF/A conversion failed)".into()),
                extra: None,
            },
            Some(0) => Done {
                message: None,
                extra: exit.extra.clone(),
            },
            Some(6) => Skipped {
                kind: ErrorKind::AlreadyHasText,
                message: "Already has text (choose Skip/Redo/Force mode to process it)".into(),
                extra: None,
            },
            Some(20) => Skipped {
                kind: ErrorKind::DigitallySigned,
                message: "Digitally signed — turn on “Process signed PDFs” to OCR it (breaks the signature)"
                    .into(),
                extra: None,
            },
            Some(8) => failed(
                false,
                ErrorKind::Encrypted,
                "Encrypted or password-protected PDF".into(),
            ),
            Some(2) => failed(
                false,
                ErrorKind::InvalidInput,
                exit.detail_or("Invalid or unsupported PDF"),
            ),
            Some(1) | Some(9) => failed(
                false,
                ErrorKind::Other,
                format!("Invalid OCR settings: {}", exit.detail_or("bad arguments")),
            ),
            Some(3) => Fatal {
                message: exit.detail_or("A required OCR component is missing"),
            },
            Some(4) => failed(
                true,
                ErrorKind::OutputError,
                exit.detail_or("Output PDF failed validation"),
            ),
            Some(5) => failed(
                true,
                ErrorKind::OutputError,
                exit.detail_or("File access error"),
            ),
            Some(c) => failed(
                true,
                ErrorKind::Other,
                format!("{} (exit {c})", exit.detail_or("OCR failed")),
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

    fn cpu_weight(s: &OcrSettings) -> u32 {
        s.jobs_per_file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> OutputPlan {
        let d = std::env::temp_dir().join("bpt-ocr-map-exit");
        OutputPlan {
            artifacts: vec![crate::output::Artifact {
                final_path: d.join("a_ocr.pdf"),
                partial_path: d.join(".a_ocr.1.bpt-partial.pdf"),
                optional: false,
            }],
            partial_dir: None,
            output: d.join("a_ocr.pdf"),
            set_folder: None,
            replace_original: false,
        }
    }

    fn exit(code: Option<i32>) -> WorkerExit {
        WorkerExit {
            code,
            ..WorkerExit::default()
        }
    }

    #[test]
    fn exit_codes() {
        let p = plan();
        assert!(matches!(
            Ocr::map_exit(&exit(Some(0)), &p),
            ExitOutcome::Done { .. }
        ));
        assert!(matches!(
            Ocr::map_exit(&exit(Some(6)), &p),
            ExitOutcome::Skipped {
                kind: ErrorKind::AlreadyHasText,
                ..
            }
        ));
        assert!(matches!(
            Ocr::map_exit(&exit(Some(20)), &p),
            ExitOutcome::Skipped {
                kind: ErrorKind::DigitallySigned,
                ..
            }
        ));
        assert!(matches!(
            Ocr::map_exit(&exit(Some(8)), &p),
            ExitOutcome::Failed {
                retryable: false,
                kind: ErrorKind::Encrypted,
                ..
            }
        ));
        assert!(matches!(
            Ocr::map_exit(&exit(Some(3)), &p),
            ExitOutcome::Fatal { .. }
        ));
        // PDF/A failure without any output written: not a success.
        assert!(matches!(
            Ocr::map_exit(&exit(Some(10)), &p),
            ExitOutcome::Failed {
                retryable: false,
                ..
            }
        ));
        assert!(matches!(
            Ocr::map_exit(&exit(None), &p),
            ExitOutcome::Failed {
                retryable: true,
                kind: ErrorKind::Crashed,
                ..
            }
        ));
    }
}
