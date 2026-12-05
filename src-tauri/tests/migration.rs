//! 8.5: an app updated from v0.1.1 picks up the queue it left behind.
//!
//!     cargo test --test migration

mod common;

use bulk_pdf_toolbox_lib::engine::{Engine, QueueState};
use bulk_pdf_toolbox_lib::model::{ConflictPolicy, JobStatus, OcrMode, OutputMode};
use bulk_pdf_toolbox_lib::tools::ocr::Ocr;
use common::*;

#[test]
fn launches_with_a_v0_1_1_queue() {
    let state = tempfile::tempdir().unwrap();
    // A real v0.1.1 state file (anonymised), saved while file 3 was running.
    std::fs::copy(
        manifest().join("tests/fixtures/v1-ocr-queue.json"),
        state.path().join("ocr-queue.json"),
    )
    .unwrap();
    // No runtime needed: nothing is started.
    let e = Engine::<Ocr>::new(
        Recorder::default(),
        state.path().to_path_buf(),
        Err("not needed".into()),
    );
    let s = e.snapshot();

    // The queue: finished files keep their results, the interrupted one is
    // queued again, and the queue waits paused for the user to resume.
    assert_eq!(s.jobs.len(), 3);
    let status: Vec<JobStatus> = s.jobs.iter().map(|j| j.status).collect();
    assert_eq!(
        status,
        vec![JobStatus::Done, JobStatus::Done, JobStatus::Queued]
    );
    assert!(s.jobs[0].output.is_some());
    assert_eq!(s.jobs[2].progress, 0.0);
    assert_eq!(s.meta.state, QueueState::Paused);

    // The settings, as the user left them, plus new options at defaults.
    let t = &s.meta.settings;
    assert_eq!(t.run.parallel_files, 4);
    assert_eq!(t.tool.jobs_per_file, 4);
    assert_eq!(t.tool.mode, OcrMode::Skip);
    assert_eq!(t.tool.languages, vec!["eng".to_string()]);
    assert_eq!(t.output.output_mode, OutputMode::Suffix);
    assert_eq!(t.output.suffix, "_ocr");
    assert_eq!(t.output.conflict, ConflictPolicy::Rename);
    assert!(!t.tool.invalidate_signatures);

    // New jobs continue the old numbering.
    let d = tempfile::tempdir().unwrap();
    let pdf = d.path().join("new.pdf");
    std::fs::write(&pdf, b"%PDF-1.7\n").unwrap();
    e.add_paths(vec![pdf]);
    assert_eq!(e.snapshot().jobs.last().unwrap().id, 6);

    // And it saves back in a form it reads again.
    e.shutdown();
    let e2 = Engine::<Ocr>::new(
        Recorder::default(),
        state.path().to_path_buf(),
        Err("not needed".into()),
    );
    assert_eq!(e2.snapshot().jobs.len(), 4);
}
