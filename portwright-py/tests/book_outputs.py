"""The book's Python outputs in docs/generated/: what an example prints against a mock scene, checked against the file
a page includes. A stale file fails the test; WW_BOOK_OUTPUTS=write (`just book-outputs`) writes it again. Name such
tests `test_book_output_*`, so that `just book-outputs` finds them. The Rust side is wire_weaver's book_outputs crate.

    from portwright.mock import MockDevice
    from book_outputs import check, transcript

    def test_book_output_meter():
        with MockDevice(scene="phone").open() as pw:
            check("basic/python/meter.txt", transcript("examples/meter.py", meter.main, pw))
"""

import contextlib
import io
import os
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
"""The repository root: docs/generated/ is below it."""

GENERATED_DIR = Path("docs") / "generated"
NAME_BYTES_MAX = 128
_SEGMENT = re.compile(r"[a-z0-9_.-]+")


def _valid_name(name):
    segments = name.split("/")
    return len(name.encode()) <= NAME_BYTES_MAX and all(
        _SEGMENT.fullmatch(s) and s not in (".", "..") for s in segments
    )


def check(name, text, root=ROOT):
    """Checks docs/generated/<name> under `root` against `text`, or writes it when WW_BOOK_OUTPUTS is `write`."""
    assert _valid_name(name), (
        f"`{name}` is not an output name: lowercase letters, digits, `_`, `-` and `.`, in `/`-separated segments, "
        f"at most {NAME_BYTES_MAX} bytes"
    )
    relative = GENERATED_DIR / name
    path = root / relative
    if os.environ.get("WW_BOOK_OUTPUTS") == "write":
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return
    on_disk = path.read_text() if path.exists() else ""
    if on_disk == text:
        return
    ours, theirs = text.splitlines(), on_disk.splitlines()
    line = next((i for i, (a, b) in enumerate(zip(ours, theirs)) if a != b), min(len(ours), len(theirs))) + 1
    raise AssertionError(f"{relative} is stale from line {line}: run `just book-outputs`")


def transcript(script, main, *args):
    """What a terminal shows for `python <script>`: the command line after `$ `, then what `main(*args)` prints."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        main(*args)
    return f"$ python {script}\n" + out.getvalue()
