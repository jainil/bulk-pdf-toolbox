"""Bulk OCR: one ``ocrmypdf.ocr()`` run.

Exit codes are ocrmypdf's (they coincide with the shared table where they
overlap), plus SIGNED for a signed input that wasn't allowed.
"""

from __future__ import annotations

from pathlib import Path

from .common import RUNTIME_MISSING, SIGNED, Done, dict_field

# The app pauses jobs by freezing the whole process tree (SIGSTOP /
# NtSuspendProcess). ocrmypdf's tesseract timeouts are wall-clock, so after a
# long pause every in-flight page would "time out" and silently lose its text
# layer. Use a week-long timeout here; the app enforces its own stall timeout
# that excludes paused time.
LONG_TIMEOUT = 7 * 24 * 3600.0

LOGGERS = ("ocrmypdf",)


def run(spec: dict, _ev=None) -> Done:
    try:
        import ocrmypdf
        from ocrmypdf.exceptions import DigitalSignatureError, ExitCode, ExitCodeException
    except Exception as e:  # missing / broken runtime
        return Done(RUNTIME_MISSING, f"Failed to load ocrmypdf: {e}")

    kwargs = dict_field(spec, "options")
    kwargs.setdefault("tesseract_timeout", LONG_TIMEOUT)
    kwargs.setdefault("tesseract_non_ocr_timeout", LONG_TIMEOUT)
    plugin = str(Path(__file__).resolve().parent.parent / "bpt_progress_plugin.py")

    try:
        code = int(
            ocrmypdf.ocr(
                spec["input"],
                spec["output"],
                plugins=[plugin],
                progress_bar=True,
                **kwargs,
            )
        )
        return Done(code, "" if code == 0 else ExitCode(code).name)
    except DigitalSignatureError as e:
        # ocrmypdf reports this as a generic input error (2); give the app a
        # distinct code so it can skip the file with a clear explanation.
        return Done(SIGNED, str(e).strip() or "digitally signed")
    except ExitCodeException as e:
        return Done(int(e.exit_code), str(e) or type(e).__name__)
