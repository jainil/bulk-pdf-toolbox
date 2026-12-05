"""Worker for Bulk PDF Toolbox.

Runs exactly one job for one tool and reports structured events to stdout,
one JSON object per line, so the Rust side can show progress without a TTY:

    {"t": "stage", "desc": "OCR", "total": 12, "unit": "page"}
    {"t": "progress", "current": 3, "total": 12}
    {"t": "log", "level": "WARNING", "msg": "..."}
    {"t": "artifact", "path": "..."}          (Split: one per part written)
    {"t": "done", "code": 0, "msg": "", "extra": {...}}

The job spec names the tool: ``{"tool": "ocr", "input": ..., ...}``; the
matching ``bpt_ops.<tool>`` module is imported lazily and does the work.
Exit codes come from one table in ``bpt_ops/common.py``.

Usage: python3 bpt_worker.py '<json job spec>'

On Unix the worker leads its own process group: if the app that launched it
dies, the watchdog thread kills the whole group so no orphaned children keep
burning CPU. On Windows the app puts the worker in a kill-on-close Job Object
instead, which the OS tears down with the app.
"""

from __future__ import annotations

import importlib
import json
import logging
import os
import signal
import sys
import threading
import time
import traceback

TOOLS = {"ocr", "extract", "compress", "split", "merge"}


def parent_watchdog(original_ppid: int) -> None:
    """Kill our process group if the launching app goes away (Unix only;
    Windows never re-parents, and the job object covers it there)."""
    while True:
        time.sleep(2)
        if os.getppid() != original_ppid:
            try:
                if hasattr(os, "killpg"):
                    os.killpg(os.getpgrp(), signal.SIGKILL)
            finally:
                os._exit(137)


def setup_logging(emit, names) -> None:
    class EventLogHandler(logging.Handler):
        def emit(self, record: logging.LogRecord) -> None:  # noqa: A003
            try:
                msg = record.getMessage()
            except Exception:  # pragma: no cover - defensive
                msg = str(record.msg)
            # We deliberately pass a huge tesseract timeout; hide the nag.
            if "is very long and may cause issues" in msg:
                return
            emit({"t": "log", "level": record.levelname, "msg": msg})

    handler = EventLogHandler()
    handler.setLevel(logging.INFO)
    for name in ("bpt", *names):
        lg = logging.getLogger(name)
        lg.setLevel(logging.INFO)
        lg.addHandler(handler)
        lg.propagate = False
    for noisy in ("pdfminer", "PIL", "pikepdf", "fontTools", "pypdfium2"):
        logging.getLogger(noisy).setLevel(logging.ERROR)


def main() -> int:
    from bpt_ops.common import CRASHED, INVALID_INPUT, RUNTIME_MISSING, Done, WorkerError, emit

    def done(code: int, msg: str = "", extra=None) -> int:
        ev = {"t": "done", "code": code, "msg": msg}
        if extra:
            ev["extra"] = extra
        emit(ev)
        return code

    if len(sys.argv) != 2:
        return done(INVALID_INPUT, "worker expects one JSON argument")
    spec = json.loads(sys.argv[1])
    tool = spec.get("tool", "ocr")
    if tool not in TOOLS:
        return done(INVALID_INPUT, f"unknown tool: {tool}")

    if os.name != "nt":
        threading.Thread(target=parent_watchdog, args=(os.getppid(),), daemon=True).start()

    try:
        op = importlib.import_module(f"bpt_ops.{tool}")
    except Exception as e:  # missing / broken runtime
        return done(RUNTIME_MISSING, f"Failed to load the {tool} tool: {e}")
    setup_logging(emit, getattr(op, "LOGGERS", ()))

    try:
        r = op.run(spec, emit)
        if isinstance(r, int):
            r = Done(r)
        return done(r.code, r.msg, r.extra)
    except WorkerError as e:
        return done(e.code, e.msg)
    except KeyboardInterrupt:
        return done(130, "interrupted")
    except MemoryError:
        return done(CRASHED, "Out of memory")
    except Exception as e:  # noqa: BLE001
        emit({"t": "log", "level": "ERROR", "msg": traceback.format_exc()})
        return done(CRASHED, f"{type(e).__name__}: {e}")


if __name__ == "__main__":
    sys.exit(main())
