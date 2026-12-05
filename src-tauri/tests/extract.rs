//! End-to-end tests of Extract text on the bundled runtime.
//!
//!     cargo test --test extract

mod common;

use std::time::Duration;

use bulk_pdf_toolbox_lib::engine::QueueState;
use bulk_pdf_toolbox_lib::model::{ErrorKind, JobStatus};
use bulk_pdf_toolbox_lib::tool::Tool;
use bulk_pdf_toolbox_lib::tools::extract::{Extract, PageSeparator};
use common::*;

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn extracts_text_and_classifies_inputs() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Extract>::new(rt.clone(), |_| {});
    fixtures(
        &rt,
        h.dir(),
        &["text", "scan", "mixed", "owner", "user", "corrupt"],
    );
    std::fs::copy(
        manifest().join("tests/fixtures/unicode.pdf"),
        h.dir().join("unicode.pdf"),
    )
    .unwrap();
    let jobs = h.run(vec![h.dir().to_path_buf()], 120);
    assert_eq!(jobs.len(), 7);

    // Text PDF: one .txt next to it, pages separated by form feeds.
    let j = h.job("text.pdf");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let out = j.output.clone().unwrap();
    assert_eq!(out, h.dir().join("text.txt"));
    let t = read(&out);
    assert!(t.contains("Page 1 line 0 the quick brown fox"));
    assert_eq!(t.matches('\u{c}').count(), 3, "4 pages, 3 separators");
    assert_eq!(j.extra.as_ref().unwrap()["pagesWithoutText"], 1);
    assert!(j.message.unwrap().starts_with("1 of 4 pages"));

    // Scan: nothing written, skipped with a pointer to OCR.
    let j = h.job("scan.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Skipped, Some(ErrorKind::NoText))
    );
    assert!(!h.dir().join("scan.txt").exists());

    // Mixed: done, with the pages lacking text counted.
    let j = h.job("mixed.pdf");
    assert_eq!(j.status, JobStatus::Done);
    assert_eq!(j.extra.as_ref().unwrap()["pagesWithoutText"], 2);

    // Owner password only opens; a user password doesn't.
    assert_eq!(h.job("owner.pdf").status, JobStatus::Done);
    let j = h.job("user.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Failed, Some(ErrorKind::Encrypted))
    );
    let j = h.job("corrupt.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Failed, Some(ErrorKind::InvalidInput))
    );

    // Unicode: conjunct ligatures come out as the right code points.
    let t = read(&h.job("unicode.pdf").output.unwrap());
    assert!(t.contains("नमस्ते क्षत्र स्वागत"), "{t:?}");
    assert!(t.contains("નમસ્તે શ્રેષ્ઠ ભારત"), "{t:?}");

    assert!(partials_in(h.dir()).is_empty());
}

#[test]
fn options_change_the_text_file() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Extract>::new(rt.clone(), |s| {
        s.tool.page_separator = PageSeparator::Marker;
        s.tool.dehyphenate = true;
        s.tool.line_endings = bulk_pdf_toolbox_lib::tools::extract::LineEndings::Crlf;
    });
    fixtures(&rt, h.dir(), &["text"]);
    h.run(vec![h.dir().join("text.pdf")], 60);
    let t = read(&h.dir().join("text.txt"));
    assert!(t.starts_with("--- Page 1 ---"));
    assert!(t.contains("--- Page 3 ---"));
    assert!(
        t.contains("\r\n") && !t.replace("\r\n", "").contains('\n'),
        "CRLF only"
    );
    // "exam-" + "Page": not joined (capital); "exam-" + "ple": joined.
    assert!(
        t.contains("exam-\r\nPage") && t.contains("example continues"),
        "{t:?}"
    );

    // Layout mode reads the same words.
    h.engine.set_settings({
        let mut s = Extract::default_settings();
        s.tool.layout = bulk_pdf_toolbox_lib::tools::extract::TextLayout::Layout;
        s
    });
    let id = h.jobs()[0].id;
    h.engine.retry(&[id]);
    h.engine.start().unwrap();
    h.wait("rerun", 60, |j, s| {
        j[0].status == JobStatus::Done && s == QueueState::Idle
    });
    let t = read(h.jobs()[0].output.as_ref().unwrap());
    assert!(t.contains("Page 3 line 4 the quick brown fox"), "{t:?}");
}

#[test]
fn pause_and_resume_a_long_file() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Extract>::new(rt.clone(), |s| {
        // Layout mode is slow enough to pause mid-file.
        s.tool.layout = bulk_pdf_toolbox_lib::tools::extract::TextLayout::Layout;
    });
    fixtures(&rt, h.dir(), &["long"]);
    h.engine.add_paths(vec![h.dir().join("long.pdf")]);
    h.engine.start().unwrap();
    h.wait("extracting", 60, |j, _| j[0].stage_current >= 5.0);
    h.engine.pause();
    assert_eq!(h.jobs()[0].status, JobStatus::Paused);
    let before = h.jobs()[0].stage_current;
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(h.jobs()[0].stage_current, before, "frozen while paused");
    h.engine.start().unwrap();
    h.wait("done", 300, |j, _| j[0].status == JobStatus::Done);
    let j = h.jobs().remove(0);
    assert_eq!(j.pages, Some(300));
    assert!(read(j.output.as_ref().unwrap()).contains("Page 300 line 4"));
}
