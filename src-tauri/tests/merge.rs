//! End-to-end tests of Merge on the bundled runtime.
//!
//!     cargo test --test merge

mod common;

use std::path::{Path, PathBuf};

use bulk_pdf_toolbox_lib::engine::Engine;
use bulk_pdf_toolbox_lib::model::{ErrorKind, JobStatus};
use bulk_pdf_toolbox_lib::tools::merge::{Merge, MergeGrouping};
use common::*;

/// Top-level bookmarks as "title: child, child".
const OUTLINE: &str = "import sys, pikepdf\n\
    p = pikepdf.open(sys.argv[1])\n\
    with p.open_outline() as o:\n\
    \x20   for it in o.root: print(it.title + ': ' + ', '.join(c.title for c in it.children))";

const FIELDS: &str = "import sys, pikepdf\n\
    p = pikepdf.open(sys.argv[1])\n\
    print(' '.join(str(f.T) for f in p.Root.AcroForm.Fields))";

fn copy(from: &Path, to: &Path) {
    std::fs::copy(from, to).unwrap();
}

#[test]
fn three_files_in_natural_order_with_bookmarks() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Merge>::new(rt.clone(), |_| {});
    let src = tempfile::tempdir().unwrap();
    fixtures(&rt, src.path(), &["text", "bookmarks", "form"]);
    copy(&src.path().join("form.pdf"), &h.dir().join("part 10.pdf")); // 1 page
    copy(&src.path().join("text.pdf"), &h.dir().join("part 2.pdf")); // 4 pages
    copy(
        &src.path().join("bookmarks.pdf"),
        &h.dir().join("part 1.pdf"),
    ); // 6 pages
    let jobs = h.run(vec![h.dir().to_path_buf()], 120);
    assert_eq!(jobs.len(), 1, "one group");
    let j = &jobs[0];
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    assert_eq!(j.inputs.len(), 3);
    let out = j.output.clone().unwrap();
    assert_eq!(out, h.dir().join("Merged.pdf"));
    assert_eq!(page_count(&rt, &out), 11);
    assert_eq!(j.extra.as_ref().unwrap()["pageCount"], 11);
    let outline = py(&rt, OUTLINE, &[&out]);
    assert_eq!(
        outline.lines().collect::<Vec<_>>(),
        vec![
            "part 1: Introduction, Résumé / CV: “2024”, नमस्ते",
            "part 2: ",
            "part 10: "
        ]
    );
    // Adding more files to a finished single merge starts a new group.
    copy(&src.path().join("text.pdf"), &h.dir().join("more.pdf"));
    h.engine.add_paths(vec![h.dir().join("more.pdf")]);
    assert_eq!(h.jobs().len(), 2);
}

#[test]
fn many_files_forms_padding_and_bad_sources() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Merge>::new(rt.clone(), |s| {
        s.tool.blank_after_odd = true;
        s.run.parallel_files = 4;
    });
    let src = tempfile::tempdir().unwrap();
    fixtures(&rt, src.path(), &["five", "form", "text", "user"]);

    // Bulk mode is simplest for several independent merges in one queue.
    h.engine.set_settings({
        let mut s = h.engine.snapshot().meta.settings;
        s.tool.grouping = MergeGrouping::PerFolder;
        s
    });
    let dir = |name: &str| {
        let d = h.dir().join(name);
        std::fs::create_dir(&d).unwrap();
        d
    };
    // 200 files × 5 pages (odd: each padded but the last).
    let many = dir("many");
    for i in 0..200 {
        copy(
            &src.path().join("five.pdf"),
            &many.join(format!("f{i}.pdf")),
        );
    }
    // The same form twice: the second field is renamed.
    let forms = dir("forms");
    copy(&src.path().join("form.pdf"), &forms.join("a.pdf"));
    copy(&src.path().join("form.pdf"), &forms.join("b.pdf"));
    // An encrypted source fails the group and is named.
    let bad = dir("bad");
    copy(&src.path().join("text.pdf"), &bad.join("a.pdf"));
    copy(&src.path().join("user.pdf"), &bad.join("locked.pdf"));

    h.run(vec![many.clone(), forms.clone(), bad.clone()], 300);
    let by = |name: &str| {
        h.jobs()
            .into_iter()
            .find(|j| j.name.as_deref() == Some(name))
            .unwrap()
    };

    let j = by("many");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    assert_eq!(
        j.output.as_deref(),
        Some(h.dir().join("many.pdf").as_path())
    );
    assert_eq!(page_count(&rt, &h.dir().join("many.pdf")), 200 * 6 - 1);

    let j = by("forms");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let out = h.dir().join("forms.pdf");
    // 1 + blank + 1
    assert_eq!(page_count(&rt, &out), 3);
    let fields = py(&rt, FIELDS, &[&out]);
    let names: Vec<&str> = fields.split_whitespace().collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1], "{fields}");
    assert_eq!(j.extra.as_ref().unwrap()["fieldsRenamed"], 1);

    let j = by("bad");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Failed, Some(ErrorKind::Encrypted))
    );
    assert!(
        j.message.as_deref().unwrap().contains("locked.pdf"),
        "{j:?}"
    );
    assert!(!h.dir().join("bad.pdf").exists());
    assert!(partials_in(h.dir()).is_empty());
}

#[test]
fn bulk_merge_makes_one_file_per_folder() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Merge>::new(rt.clone(), |s| {
        s.tool.grouping = MergeGrouping::PerFolder;
    });
    let src = tempfile::tempdir().unwrap();
    fixtures(&rt, src.path(), &["text"]);
    let mut roots = Vec::new();
    for (name, n) in [("Jan", 2), ("Feb", 3), ("Mar", 1)] {
        let d = h.dir().join(name);
        std::fs::create_dir(&d).unwrap();
        for i in 0..n {
            copy(&src.path().join("text.pdf"), &d.join(format!("{i}.pdf")));
        }
        roots.push(d);
    }
    let jobs = h.run(roots, 120);
    assert_eq!(jobs.len(), 3);
    for (name, n) in [("Jan", 2), ("Feb", 3), ("Mar", 1)] {
        let out = h.dir().join(format!("{name}.pdf"));
        assert_eq!(page_count(&rt, &out), 4 * n, "{name}");
    }
}

/// 7.11: groups, their manual order and chosen output survive a restart.
#[test]
fn groups_and_their_order_persist() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Merge>::new(rt.clone(), |_| {});
    fixtures(&rt, h.dir(), &["text", "five", "form"]);
    h.engine.add_paths(vec![h.dir().to_path_buf()]);
    let j = h.jobs().remove(0);
    let names = |v: &[PathBuf]| -> Vec<String> {
        v.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect()
    };
    assert_eq!(names(&j.inputs), vec!["five.pdf", "form.pdf", "text.pdf"]);

    let mut order = j.inputs.clone();
    order.reverse();
    h.engine.set_inputs(j.id, order.clone()).unwrap();
    let target = h.dir().join("Book.pdf");
    h.engine.set_target(j.id, Some(target.clone())).unwrap();
    // Files from elsewhere can't be slipped in.
    assert!(
        h.engine
            .set_inputs(j.id, vec![PathBuf::from("/etc/hosts")])
            .is_err()
    );
    // Move one file into a new group.
    h.engine
        .move_inputs(j.id, None, vec![order[0].clone()])
        .unwrap();
    assert_eq!(h.jobs().len(), 2);
    h.engine.shutdown();

    let e2 = Engine::<Merge>::new(
        Recorder::default(),
        h.state_dir.path().to_path_buf(),
        Ok(rt.clone()),
    );
    let jobs = e2.snapshot().jobs;
    assert_eq!(jobs.len(), 2);
    assert_eq!(names(&jobs[0].inputs), vec!["form.pdf", "five.pdf"]);
    assert_eq!(jobs[0].target.as_deref(), Some(target.as_path()));
    assert_eq!(names(&jobs[1].inputs), vec!["text.pdf"]);
    assert_eq!(jobs[0].input, jobs[0].inputs[0]);
}
