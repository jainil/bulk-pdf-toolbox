//! Compress: one PDF in, one smaller PDF out (pikepdf + Pillow + pngquant;
//! see `bpt_ops/compress.py` and the spike in docs/tools-plan.md 5.0).

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{ErrorKind, Job, OutputRules, SettingsPart, ToolPart, ToolSettings};
use crate::output::{self, OutputPlan, PlanError};
use crate::tool::{ExitOutcome, Tool, WorkerCode, WorkerExit, common_exit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Structure only; images untouched.
    Lossless,
    /// 150 dpi, JPEG 75, pngquant 65–80.
    Balanced,
    /// 100 dpi, JPEG 60, pngquant 40–60.
    Strong,
    /// The values below.
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CompressSettings {
    pub preset: Preset,
    /// Custom only.
    pub target_dpi: u32,
    pub jpeg_quality: u32,
    pub pngquant: bool,
    pub pngquant_quality: [u32; 2],
    pub remove_metadata: bool,
    pub remove_thumbnails: bool,
    /// Compress digitally signed PDFs anyway, invalidating their signatures.
    pub invalidate_signatures: bool,
}

impl Default for CompressSettings {
    fn default() -> Self {
        CompressSettings {
            preset: Preset::Balanced,
            target_dpi: 150,
            jpeg_quality: 75,
            pngquant: true,
            pngquant_quality: [65, 80],
            remove_metadata: false,
            remove_thumbnails: true,
            invalidate_signatures: false,
        }
    }
}

impl SettingsPart for CompressSettings {
    fn sanitize(&mut self, _: &OutputRules) {
        self.target_dpi = self.target_dpi.clamp(36, 600);
        self.jpeg_quality = self.jpeg_quality.clamp(10, 95);
        let [lo, hi] = self.pngquant_quality;
        let (lo, hi) = (lo.min(100), hi.min(100));
        self.pngquant_quality = [lo.min(hi), hi.max(lo)];
    }
}

impl ToolPart for CompressSettings {
    const OUTPUT: OutputRules = OutputRules {
        default_suffix: "_compressed",
        extension: "pdf",
        allow_replace: true,
    };
}

pub struct Compress;

impl Tool for Compress {
    const ID: &'static str = "compress";
    const NAME: &'static str = "compression";
    type Settings = CompressSettings;

    fn plan(
        job: &Job,
        s: &ToolSettings<CompressSettings>,
        taken: &HashSet<PathBuf>,
    ) -> Result<OutputPlan, PlanError> {
        output::plan(job, &s.output, &CompressSettings::OUTPUT, false, taken)
    }

    fn worker_spec(job: &Job, plan: &OutputPlan, s: &ToolSettings<CompressSettings>) -> Value {
        json!({
            "input": job.input,
            "output": plan.partial_path(),
            "options": s.tool,
        })
    }

    fn stage_span(desc: &str) -> (f64, f64) {
        match desc {
            "Images" => (0.0, 0.85),
            _ => (0.85, 0.99),
        }
    }

    fn map_exit(exit: &WorkerExit, _plan: &OutputPlan) -> ExitOutcome {
        match exit.code.and_then(WorkerCode::from_code) {
            Some(WorkerCode::NothingToDo) => ExitOutcome::Skipped {
                kind: ErrorKind::NoSavings,
                message: "Already optimized — compressing wouldn't make it smaller".into(),
                extra: exit.extra.clone(),
            },
            _ => common_exit(
                exit,
                "Digitally signed — turn on “Process signed PDFs” to compress it (breaks the signature)",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_sanitize() {
        let s = Compress::default_settings();
        assert_eq!(s.output.suffix, "_compressed");
        assert_eq!(s.tool.preset, Preset::Balanced);
        let mut t = CompressSettings {
            target_dpi: 5000,
            jpeg_quality: 0,
            pngquant_quality: [90, 120],
            ..CompressSettings::default()
        };
        t.sanitize(&CompressSettings::OUTPUT);
        assert_eq!((t.target_dpi, t.jpeg_quality), (600, 10));
        assert_eq!(t.pngquant_quality, [90, 100]);
        // Wire format the worker reads.
        let v = serde_json::to_value(&s.tool).unwrap();
        assert_eq!(v["preset"], "balanced");
        assert_eq!(v["pngquantQuality"], json!([65, 80]));
    }

    #[test]
    fn nothing_saved_is_skipped() {
        let p = OutputPlan {
            artifacts: vec![],
            partial_dir: None,
            output: PathBuf::new(),
            set_folder: None,
            replace_original: false,
        };
        let e = WorkerExit {
            code: Some(6),
            ..WorkerExit::default()
        };
        assert!(matches!(
            Compress::map_exit(&e, &p),
            ExitOutcome::Skipped {
                kind: ErrorKind::NoSavings,
                ..
            }
        ));
    }
}
