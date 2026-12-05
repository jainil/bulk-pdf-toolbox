"""One module per tool. Each exposes ``run(spec, ev) -> Done | int``.

Modules are imported lazily by ``bpt_worker.py``, so a tool only pays for
the libraries it uses (Extract text doesn't import ocrmypdf).
"""
