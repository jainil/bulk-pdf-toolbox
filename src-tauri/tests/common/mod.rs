//! Shared harness for the per-tool end-to-end tests, run against the real
//! bundled runtime. Tests skip (pass with a note) when it isn't built.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bulk_pdf_toolbox_lib::engine::{Engine, EventSink, QueueState};
use bulk_pdf_toolbox_lib::model::{Job, JobStatus, ToolSettings};
use bulk_pdf_toolbox_lib::runtime::Runtime;
use bulk_pdf_toolbox_lib::tool::Tool;
use serde_json::Value;

#[derive(Clone, Default)]
pub struct Recorder(pub Arc<Mutex<Vec<(String, Value)>>>);

impl EventSink for Recorder {
    fn emit(&self, event: &str, payload: Value) {
        self.0.lock().unwrap().push((event.to_string(), payload));
    }
}

pub fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn runtime() -> Option<Runtime> {
    let root = manifest().join("resources/runtime");
    let py = if cfg!(windows) {
        "python/python.exe"
    } else {
        "python/bin/python3"
    };
    if !root.join(py).is_file() {
        eprintln!(
            "SKIP: bundled runtime missing; run scripts/bundle-runtime-macos.sh / -windows.ps1"
        );
        return None;
    }
    Some(Runtime::from_dirs(
        &root,
        &manifest().join("resources/worker"),
    ))
}

/// Build fixtures (see tests/fixtures/make_fixtures.py) into `dir`.
pub fn fixtures(rt: &Runtime, dir: &Path, names: &[&str]) {
    let st = rt
        .std_command(&rt.python)
        .arg(manifest().join("tests/fixtures/make_fixtures.py"))
        .arg(dir)
        .args(names)
        .status()
        .unwrap();
    assert!(st.success(), "make_fixtures.py failed");
}

/// Run Python with the bundled runtime and return stdout.
pub fn py(rt: &Runtime, script: &str, args: &[&Path]) -> String {
    let out = rt
        .std_command(&rt.python)
        .args(["-c", script])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "python failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

pub fn page_count(rt: &Runtime, pdf: &Path) -> usize {
    py(
        rt,
        "import sys,pikepdf; print(len(pikepdf.open(sys.argv[1]).pages))",
        &[pdf],
    )
    .trim()
    .parse()
    .unwrap()
}

pub struct Harness<T: Tool> {
    pub engine: Arc<Engine<T>>,
    pub events: Recorder,
    pub state_dir: tempfile::TempDir,
    pub files: tempfile::TempDir,
    /// `files`, canonicalized like the paths the engine stores.
    pub dir: PathBuf,
    pub rt: Runtime,
}

impl<T: Tool> Harness<T> {
    pub fn new(rt: Runtime, f: impl FnOnce(&mut ToolSettings<T::Settings>)) -> Self {
        // Replace mode "trashes" into a temp dir, never the user's Trash.
        // SAFETY: every test sets the same value; nothing reads it concurrently
        // in a way that could observe a torn write.
        unsafe {
            std::env::set_var(
                "BPT_TRASH_DIR",
                std::env::temp_dir().join(format!("bpt-test-trash-{}", std::process::id())),
            )
        };
        let state_dir = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        let events = Recorder::default();
        let engine = Engine::<T>::new(
            events.clone(),
            state_dir.path().to_path_buf(),
            Ok(rt.clone()),
        );
        let mut s = T::default_settings();
        s.run.parallel_files = 2;
        f(&mut s);
        engine.set_settings(s);
        engine.spawn_loops();
        let dir = dunce::canonicalize(files.path()).unwrap();
        Harness {
            engine,
            events,
            state_dir,
            files,
            dir,
            rt,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.engine.snapshot().jobs
    }

    pub fn job(&self, file: &str) -> Job {
        self.jobs()
            .into_iter()
            .find(|j| j.input.file_name().unwrap() == file)
            .unwrap_or_else(|| panic!("no job for {file}"))
    }

    pub fn wait(&self, what: &str, secs: u64, f: impl Fn(&[Job], QueueState) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let s = self.engine.snapshot();
            if f(&s.jobs, s.meta.state) {
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "timed out waiting for {what}: state={:?} jobs={:#?}",
                    s.meta.state,
                    s.jobs
                        .iter()
                        .map(|j| (j.id, j.status, j.message.clone()))
                        .collect::<Vec<_>>()
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Add `paths`, start, and wait until the queue drains.
    pub fn run(&self, paths: Vec<PathBuf>, secs: u64) -> Vec<Job> {
        self.engine.add_paths(paths);
        self.engine.start().unwrap();
        self.wait("queue drained", secs, |j, s| {
            s == QueueState::Idle && j.iter().all(|j| j.status.is_finished())
        });
        self.jobs()
    }
}

pub fn count(jobs: &[Job], s: JobStatus) -> usize {
    jobs.iter().filter(|j| j.status == s).count()
}

pub fn partials_in(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".bpt-partial"))
        .map(|e| e.into_path())
        .collect()
}

/// Lowest per-page SSIM of the first pages of two PDFs (pdfium at 72 dpi; see
/// scripts/compress-bench.py). 1.0 means identical.
pub fn similarity(rt: &Runtime, a: &Path, b: &Path) -> f64 {
    let bench = manifest().join("../scripts/compress-bench.py");
    py(
        rt,
        "import sys, importlib.util as u\n\
         s = u.spec_from_file_location('bench', sys.argv[1]); m = u.module_from_spec(s); s.loader.exec_module(m)\n\
         print(m.similarity(sys.argv[2], sys.argv[3]))",
        &[&bench, a, b],
    )
    .trim()
    .parse()
    .unwrap()
}

/// pdfium's text of every page, joined.
pub fn pdf_text(rt: &Runtime, pdf: &Path) -> String {
    py(
        rt,
        "import sys, pypdfium2 as p\n\
         d = p.PdfDocument(sys.argv[1])\n\
         print('\\f'.join(d[i].get_textpage().get_text_range() for i in range(len(d))))",
        &[pdf],
    )
}
