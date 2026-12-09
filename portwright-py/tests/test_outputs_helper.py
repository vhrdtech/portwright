"""The book outputs helper (book_outputs.py) on a scratch root: write, pass, then fail when stale."""

import pytest

from book_outputs import check, transcript
from portwright.mock import MockDevice


def meter(pw):
    reading = pw.meter.read()
    print(f"{reading.current * 1000:.0f} mA")


def test_writes_then_passes_then_fails_when_stale(tmp_path, monkeypatch):
    with MockDevice(scene="phone").open() as pw:
        text = transcript("examples/meter.py", meter, pw)
    assert text.startswith("$ python examples/meter.py\n")
    assert text.endswith(" mA\n")
    monkeypatch.delenv("WW_BOOK_OUTPUTS", raising=False)
    with pytest.raises(AssertionError, match="is stale from line 1"):
        check("ex/meter.txt", text, root=tmp_path)
    monkeypatch.setenv("WW_BOOK_OUTPUTS", "write")
    check("ex/meter.txt", text, root=tmp_path)
    assert (tmp_path / "docs/generated/ex/meter.txt").read_text() == text
    monkeypatch.delenv("WW_BOOK_OUTPUTS")
    check("ex/meter.txt", text, root=tmp_path)
    with pytest.raises(AssertionError, match=r"^docs/generated/ex/meter.txt is stale from line 2: run `just book-outputs`$"):
        check("ex/meter.txt", "$ python examples/meter.py\n0 mA\n", root=tmp_path)


@pytest.mark.parametrize("name", ["../out.txt", "/abs.txt", "a//b.txt", "Up.txt", "a/./b.txt", ""])
def test_names_stay_inside_the_directory(tmp_path, name):
    with pytest.raises(AssertionError, match="not an output name"):
        check(name, "", root=tmp_path)
