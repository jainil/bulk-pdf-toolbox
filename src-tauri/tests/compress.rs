//! End-to-end tests of Compress on the bundled runtime.
//!
//!     cargo test --test compress

mod common;

use bulk_pdf_toolbox_lib::engine::QueueControl;
use bulk_pdf_toolbox_lib::model::{ErrorKind, JobStatus, OutputMode};
use bulk_pdf_toolbox_lib::tools::compress::{Compress, Preset};
use common::*;

fn size(p: &std::path::Path) -> u64 {
    std::fs::metadata(p).unwrap().len()
}

/// Python snippet: does the output still have an image with a soft mask /
/// a CMYK JPEG?
const IMAGES: &str = "import sys, pikepdf\n\
    p = pikepdf.open(sys.argv[1])\n\
    for pg in p.pages:\n\
    \x20   for x in pg.images.values():\n\
    \x20       f = x.get('/Filter'); f = [str(v) for v in f] if isinstance(f, pikepdf.Array) else [str(f)]\n\
    \x20       print(x.Width, '/SMask' in x, str(x.get('/ColorSpace')), '/DCTDecode' in f)";

#[test]
fn compresses_and_classifies_inputs() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Compress>::new(rt.clone(), |_| {});
    fixtures(
        &rt,
        h.dir(),
        &[
            "photo", "text", "smask", "cmyk", "signed", "user", "corrupt",
        ],
    );
    h.run(vec![h.dir().to_path_buf()], 300);

    // A 300-dpi photo PDF: much smaller, and still looks the same.
    let j = h.job("photo.pdf");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let out = j.output.clone().unwrap();
    assert_eq!(out, h.dir().join("photo_compressed.pdf"));
    assert!(size(&out) * 2 < size(&j.input), "at least halved");
    assert!(j.extra.as_ref().unwrap()["savedBytes"].as_u64().unwrap() > 0);
    let sim = similarity(&rt, &j.input, &out);
    assert!(sim > 0.9, "SSIM {sim}");

    // A digital text PDF never grows, and its text is unchanged.
    let j = h.job("text.pdf");
    match j.status {
        JobStatus::Done => {
            let out = j.output.unwrap();
            assert!(size(&out) < size(&j.input));
            assert_eq!(pdf_text(&rt, &out), pdf_text(&rt, &j.input));
        }
        JobStatus::Skipped => assert_eq!(j.error_kind, Some(ErrorKind::NoSavings)),
        s => panic!("text.pdf: {s:?}"),
    }

    // Transparency survives: the masked image keeps its SMask.
    let j = h.job("smask.pdf");
    assert_eq!(j.status, JobStatus::Done, "{j:?}");
    let out = j.output.unwrap();
    let imgs = py(&rt, IMAGES, &[&out]);
    assert!(imgs.lines().any(|l| l.contains(" True ")), "{imgs}");
    assert!(similarity(&rt, &j.input, &out) > 0.9);

    // A CMYK JPEG is left as a CMYK JPEG (whether or not the file shrank).
    let j = h.job("cmyk.pdf");
    let out = j.output.clone().unwrap_or(j.input.clone());
    let imgs = py(&rt, IMAGES, &[&out]);
    assert!(imgs.contains("/DeviceCMYK True"), "{imgs}");
    assert!(similarity(&rt, &j.input, &out) > 0.98);

    let j = h.job("signed.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Skipped, Some(ErrorKind::DigitallySigned))
    );
    let j = h.job("user.pdf");
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Failed, Some(ErrorKind::Encrypted))
    );
    assert_eq!(h.job("corrupt.pdf").status, JobStatus::Failed);
    assert!(!h.dir().join("signed_compressed.pdf").exists());
    assert!(partials_in(h.dir()).is_empty());
}

#[test]
fn already_compressed_is_skipped_and_replace_keeps_the_original() {
    let Some(rt) = runtime() else { return };
    let h = Harness::<Compress>::new(rt.clone(), |s| {
        s.tool.preset = Preset::Strong;
        s.output.output_mode = OutputMode::Replace;
    });
    fixtures(&rt, h.dir(), &["photo"]);
    let photo = h.dir().join("photo.pdf");
    let before = size(&photo);

    // First pass replaces the original with the smaller file.
    h.run(vec![photo.clone()], 120);
    assert_eq!(h.jobs()[0].status, JobStatus::Done);
    let after = size(&photo);
    assert!(after < before / 2);
    let bytes = std::fs::read(&photo).unwrap();

    // Second pass has nothing left to gain: skipped, file untouched.
    h.engine.clear(&[JobStatus::Done]);
    h.run(vec![photo.clone()], 120);
    let j = h.jobs().remove(0);
    assert_eq!(
        (j.status, j.error_kind),
        (JobStatus::Skipped, Some(ErrorKind::NoSavings)),
        "{j:?}"
    );
    assert_eq!(std::fs::read(&photo).unwrap(), bytes);
    assert!(partials_in(h.dir()).is_empty());
}
