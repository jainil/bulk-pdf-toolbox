//! End-to-end tests of Split on the bundled runtime.
//!
//!     cargo test --test split

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use bulk_pdf_toolbox_lib::engine::QueueControl;
use bulk_pdf_toolbox_lib::model::{ConflictPolicy, ErrorKind, JobStatus};
use bulk_pdf_toolbox_lib::tools::split::{Split, SplitMode};
use common::*;

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with('.'))
        .collect();
    v.sort();
    v
}

#[test]
fn every_n_with_a_remainder_and_signed_input() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Split>::new(rt.clone(), |s| {
        s.tool.every = 3;
    });
    fixtures(&rt, h.dir(), &["text", "signed", "user", "corrupt"]);
    h.run(vec![h.dir().to_path_buf()], 120);

    // 4 pages every 3: 3 + 1, named {name}_{n}.
    let j = h.job("text.pdf");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    assert_eq!(
        j.outputs,
        vec![h.dir().join("text_01.pdf"), h.dir().join("text_02.pdf")]
    );
    assert_eq!(
        j.output.as_deref(),
        Some(h.dir().join("text_01.pdf").as_path())
    );
    assert_eq!(page_count(&rt, &j.outputs[0]), 3);
    assert_eq!(page_count(&rt, &j.outputs[1]), 1);
    assert_eq!(j.extra.as_ref().unwrap()["partCount"], 2);
    assert!(pdf_text(&rt, &j.outputs[0]).contains("Page 3 line 0"));

    // Signed: split anyway (the source isn't changed), with a warning.
    let j = h.job("signed.pdf");
    assert_eq!(j.status, JobStatus::Done);
    assert!(j.warnings >= 1);

    assert_eq!(h.job("user.pdf").error_kind, Some(ErrorKind::Encrypted));
    assert_eq!(h.job("corrupt.pdf").status, JobStatus::Failed);
    assert!(partials_in(h.dir()).is_empty());
}

#[test]
fn ranges_into_a_folder_per_file_and_conflicts() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Split>::new(rt.clone(), |s| {
        s.tool.mode = SplitMode::Ranges;
        s.tool.ranges = "1-2, 3-, odd, 9-12".into();
        s.tool.template = "{name} p{start}-{end}".into();
        s.tool.folder_per_file = true;
    });
    fixtures(&rt, h.dir(), &["text"]);
    let input = h.dir().join("text.pdf");
    h.run(vec![input.clone()], 60);
    let j = h.jobs().remove(0);
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let folder = h.dir().join("text");
    assert_eq!(j.output.as_deref(), Some(folder.as_path()));
    // 9-12 lies past page 4: left out with a warning.
    assert_eq!(
        names(&folder),
        vec!["text p1-2.pdf", "text p1-3.pdf", "text p3-4.pdf"]
    );
    assert_eq!(
        page_count(&rt, &folder.join("text p1-3.pdf")),
        2,
        "odd pages: 1 and 3"
    );
    assert!(j.warnings >= 1);

    // Again with "Keep both": the whole set goes into "text (1)".
    h.engine.clear(&[JobStatus::Done]);
    h.run(vec![input.clone()], 60);
    assert_eq!(
        h.jobs()[0].output.as_deref(),
        Some(h.dir().join("text (1)").as_path())
    );
    assert_eq!(names(&h.dir().join("text (1)")).len(), 3);

    // And with "Skip": nothing written.
    h.engine.set_settings({
        let mut s = h.engine.snapshot().meta.settings;
        s.output.conflict = ConflictPolicy::Skip;
        s
    });
    h.engine.clear(&[JobStatus::Done]);
    h.run(vec![input.clone()], 60);
    let j = h.jobs().remove(0);
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Skipped, Some(ErrorKind::OutputExists)),
        "{j:?}"
    );
    assert!(!h.dir().join("text (2)").exists());
    assert!(partials_in(h.dir()).is_empty());
}

#[test]
fn bookmarks_with_unicode_titles_and_none() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Split>::new(rt.clone(), |s| {
        s.tool.mode = SplitMode::Bookmarks;
        s.tool.template = "{n} {title}".into();
    });
    fixtures(&rt, h.dir(), &["bookmarks", "text"]);
    h.run(vec![h.dir().to_path_buf()], 60);
    let j = h.job("bookmarks.pdf");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let got: Vec<String> = j
        .outputs
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        got,
        vec![
            "01 Introduction.pdf",
            "02 Résumé _ CV_ “2024”.pdf",
            "03 नमस्ते.pdf"
        ]
    );
    assert!(j.outputs.iter().all(|p| page_count(&rt, p) == 2));

    let j = h.job("text.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Skipped, Some(ErrorKind::NoBookmarks))
    );
}

#[test]
fn every_page_of_500() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Split>::new(rt.clone(), |s| s.tool.mode = SplitMode::Pages);
    fixtures(&rt, h.dir(), &["long500"]);
    let t = Instant::now();
    h.run(vec![h.dir().join("long500.pdf")], 300);
    let secs = t.elapsed().as_secs_f64();
    eprintln!("split 500 pages into 500 files: {secs:.1}s");
    let j = h.jobs().remove(0);
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    assert_eq!(j.outputs.len(), 500);
    assert_eq!(j.outputs[0], h.dir().join("long500_001.pdf"));
    assert!(pdf_text(&rt, &j.outputs[499]).contains("Page 500 line 0"));
    assert!(secs < 120.0, "took {secs:.1}s");
}

/// A crash mid-split leaves no visible parts, and the next launch deletes
/// the partial folder. Unix: pausing stops the worker with SIGSTOP.
#[cfg(unix)]
#[test]
fn crash_mid_split_leaves_nothing_visible() {
    use bulk_pdf_toolbox_lib::engine::Engine;
    let Some(rt) = runtime() else { return };
    let h = Harness::<Split>::new(rt.clone(), |s| s.tool.mode = SplitMode::Pages);
    fixtures(&rt, h.dir(), &["long500"]);
    h.engine.add_paths(vec![h.dir().join("long500.pdf")]);
    h.engine.start().unwrap();
    // Splitting is fast: freeze the worker as soon as it runs.
    h.wait("running", 60, |j, _| j[0].status == JobStatus::Running);
    h.engine.pause();
    assert_eq!(h.jobs()[0].status, JobStatus::Paused);
    std::thread::sleep(Duration::from_millis(2500)); // let the periodic save run
    assert_eq!(partials_in(h.dir()).len(), 1, "one partial folder");
    assert_eq!(names(h.dir()), vec!["long500.pdf"], "no visible parts");

    // Crash: no shutdown, a new engine on the same state dir.
    let e2 = Engine::<Split>::new(
        Recorder::default(),
        h.state_dir.path().to_path_buf(),
        Ok(rt.clone()),
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(partials_in(h.dir()).is_empty(), "partial folder cleaned up");
    assert_eq!(names(h.dir()), vec!["long500.pdf"]);
    assert_eq!(e2.snapshot().jobs[0].status, JobStatus::Queued);
    h.engine.stop();
}
