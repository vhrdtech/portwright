"""The Python outputs of the book's Scripting pages (docs/basic/python.md), in docs/generated/basic/python/."""

import contextlib
import io

from book_outputs import check

# --8<-- [start:test]
import first_steps
from portwright.mock import MockDevice


def test_first_steps_powers_the_phone():
    with MockDevice(scene="phone").open() as pw:
        first_steps.main(pw)
        assert pw.power.state.on
        assert pw.meter.totals().peak_current < 2.0
# --8<-- [end:test]


def uv_run(script, main, *args):
    """What a terminal shows for `uv run <script>`, the way the book runs examples: the command line, then what
    `main(*args)` prints."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        main(*args)
    return f"$ uv run {script}\n" + out.getvalue()


def first_steps_output():
    with MockDevice(scene="phone").open() as pw:
        return uv_run("first_steps.py", first_steps.main, pw)


def test_book_output_python_first_steps():
    output = first_steps_output()
    assert output == first_steps_output(), "two mocks print the same"
    check("basic/python/first_steps.txt", output)
