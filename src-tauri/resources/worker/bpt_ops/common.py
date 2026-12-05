"""Helpers shared by every op: events, exit codes, opening PDFs."""

from __future__ import annotations

import json
import sys
import threading
import time
from dataclasses import dataclass
from typing import Any

# ---------------------------------------------------------------- exit codes
# One table for every op. Mirrored by `WorkerCode` in src-tauri/src/tool.rs;
# a Rust test parses this block to catch drift, so keep the `NAME = n` form.
OK = 0
INVALID_INPUT = 2
RUNTIME_MISSING = 3
OUTPUT_ERROR = 4
NOTHING_TO_DO = 6  # tool-defined: already has text / no text / no savings
ENCRYPTED = 8
CRASHED = 15
SIGNED = 20
# end of exit codes

_emit_lock = threading.Lock()


def emit(obj: dict) -> None:
    line = json.dumps(obj, ensure_ascii=False)
    with _emit_lock:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


@dataclass
class Done:
    """What an op returns: an exit code plus optional message and stats
    (shown in the job row via ``job.extra``)."""

    code: int = OK
    msg: str = ""
    extra: dict[str, Any] | None = None


class WorkerError(Exception):
    """Raise to end the op with a specific exit code."""

    def __init__(self, code: int, msg: str):
        super().__init__(msg)
        self.code = code
        self.msg = msg


class Progress:
    """Emits ``stage`` / ``progress`` events, throttled to ~4 per second."""

    def __init__(self) -> None:
        self._last = 0.0
        self.total: float | None = None

    def stage(self, desc: str, total: float | None = None, unit: str | None = None) -> None:
        self.total = total
        self._last = 0.0
        emit({"t": "stage", "desc": desc, "total": total, "unit": unit})

    def update(self, current: float, *, force: bool = False) -> None:
        now = time.monotonic()
        done = bool(self.total) and current >= (self.total or 0)
        if force or done or now - self._last >= 0.25:
            self._last = now
            emit({"t": "progress", "current": current, "total": self.total})


def log(level: str, msg: str) -> None:
    emit({"t": "log", "level": level, "msg": msg})


def artifact(path: str) -> None:
    """Tell the app a part was written (Split shows "part 3/7")."""
    emit({"t": "artifact", "path": str(path)})


def open_pdf(path: str, *, allow_owner_password: bool = True):
    """Open with pikepdf, mapping failures onto the shared exit codes:
    a password-protected file -> ENCRYPTED, a broken one -> INVALID_INPUT.

    A PDF with only an owner password (permissions) opens with an empty
    user password, like every PDF viewer does.
    """
    import pikepdf

    try:
        return pikepdf.open(path, password="")
    except pikepdf.PasswordError as e:
        raise WorkerError(ENCRYPTED, "Encrypted or password-protected PDF") from e
    except pikepdf.PdfError as e:
        raise WorkerError(INVALID_INPUT, f"Invalid or unsupported PDF: {e}") from e
    except FileNotFoundError as e:
        raise WorkerError(INVALID_INPUT, f"Input file not found: {path}") from e


def is_signed(pdf) -> bool:
    """Whether the document carries a digital signature: AcroForm
    /SigFlags has SignaturesExist (bit 1), or a signature field has a value."""
    root = pdf.Root
    form = root.get("/AcroForm")
    if form is None:
        return False
    flags = int(form.get("/SigFlags", 0) or 0)
    if flags & 1:
        return True
    for f in form.get("/Fields", []) or []:
        try:
            if f.get("/FT") == "/Sig" and f.get("/V") is not None:
                return True
        except Exception:  # noqa: BLE001 - malformed fields aren't signatures
            continue
    return False


def check_signature(pdf, allowed: bool, what: str) -> None:
    """Exit SIGNED unless the user allowed invalidating signatures."""
    if not allowed and is_signed(pdf):
        raise WorkerError(SIGNED, f"Digitally signed; {what} would invalidate the signature")


def dict_field(spec: dict, key: str) -> dict:
    v = spec.get(key) or {}
    return v if isinstance(v, dict) else {}


__all__ = [
    "OK", "INVALID_INPUT", "RUNTIME_MISSING", "OUTPUT_ERROR", "NOTHING_TO_DO",
    "ENCRYPTED", "CRASHED", "SIGNED", "Done", "WorkerError", "Progress", "emit",
    "log", "artifact", "open_pdf", "is_signed", "check_signature", "dict_field",
]
