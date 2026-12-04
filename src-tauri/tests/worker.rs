//! Checks of the Python worker itself, on the bundled runtime.
//! Skipped (pass with a note) when the runtime hasn't been built.

use std::path::PathBuf;

use bulk_pdf_toolbox_lib::runtime::Runtime;

fn runtime() -> Option<Runtime> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("resources/runtime");
    let py = if cfg!(windows) {
        "python/python.exe"
    } else {
        "python/bin/python3"
    };
    if !root.join(py).is_file() {
        eprintln!("SKIP: bundled runtime missing");
        return None;
    }
    Some(Runtime::from_dirs(
        &root,
        &manifest.join("resources/worker"),
    ))
}

/// 2.3: the dispatcher and shared helpers import no heavy library, so a tool
/// pays only for what its own op imports.
#[test]
fn worker_imports_ops_lazily() {
    let Some(rt) = runtime() else { return };
    let dir = rt.worker.parent().unwrap();
    let out = rt
        .std_command(&rt.python)
        .current_dir(dir)
        .args([
            "-c",
            "import sys, bpt_worker, bpt_ops.common; \
             heavy = [m for m in ('ocrmypdf', 'pikepdf', 'pypdfium2', 'PIL', 'pdfminer') if m in sys.modules]; \
             print(heavy); sys.exit(1 if heavy else 0)",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "eagerly imported: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn unknown_tool_is_rejected() {
    let Some(rt) = runtime() else { return };
    let out = rt
        .std_command(&rt.python)
        .arg(&rt.worker)
        .arg(r#"{"tool":"nope"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("unknown tool"));
}
