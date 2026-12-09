"""The Python outputs of the book's Advanced automation pages (docs/advanced/), in docs/generated/advanced/.

The examples wait with `time.sleep` and read the meter with single readings. On the mock, `time.sleep` moves the
scene clock instead of waiting: the scene stands still between calls, so every run prints the same.
"""

import contextlib
import io
import sys
from pathlib import Path

import pytest
from _pytest import timing

import energy_per_boot
import portwright
import power_cuts
from book_outputs import check
from portwright.mock import MockDevice

EXAMPLES = Path(__file__).resolve().parents[1] / "examples"


# --8<-- [start:scene_time]
class SceneTime:
    """`time.sleep` that moves the mock's scene clock, and a clock that counts the time slept."""

    def __init__(self, mock):
        self.mock = mock
        self.now = 0.0

    def sleep(self, seconds):
        self.mock.advance(seconds)
        self.now += seconds

    def clock(self):
        return self.now


@pytest.fixture
def scene_time(monkeypatch):
    """Starts SceneTime on a mock: `scene_time(scene)` gives the mock with `time.sleep` moving its scene."""

    def start(scene):
        mock = MockDevice(scene=scene)
        clock = SceneTime(mock)
        monkeypatch.setattr("time.sleep", clock.sleep)
        return mock, clock

    return start
# --8<-- [end:scene_time]


def uv_run(script, main, *args):
    """What a terminal shows for `uv run <script>`: the command line, then what `main(*args)` prints."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        main(*args)
    return f"$ uv run {script}\n" + out.getvalue()


def power_cuts_output(scene_time):
    mock, _ = scene_time("booting-board")
    with mock.open() as pw:
        output = uv_run("power_cuts.py", power_cuts.main, pw, 8, 1)
        assert mock.vbus_cycles == 16
        return output


def test_book_output_power_cuts(scene_time):
    output = power_cuts_output(scene_time)
    assert output == power_cuts_output(scene_time), "two mocks print the same"
    assert output.endswith("8 of 8 cuts survived\n")
    check("advanced/power_cut_tests/power_cuts.txt", output)


def test_power_cuts_fail_on_a_board_that_draws_too_much(scene_time):
    mock, _ = scene_time("phone")
    with mock.open() as pw:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            failed = power_cuts.main(pw, rounds=2, seed=1)
    assert failed == 2
    assert out.getvalue().endswith("0 of 2 cuts survived\n")


def energy_output(scene_time):
    mock, _ = scene_time("booting-board")
    with mock.open() as pw:
        output = uv_run("energy_per_boot.py", energy_per_boot.main, pw)
        assert not pw.power.state.on
        return output


def test_book_output_energy_per_boot(scene_time):
    output = energy_output(scene_time)
    assert output == energy_output(scene_time), "two mocks print the same"
    check("advanced/energy_per_operation/energy_per_boot.txt", output)


def run_hil_tests(scene, scene_time, monkeypatch, capsys, tmp_path):
    """Runs examples/hil with pytest in this process against a mock with `scene`, the way the book shows it, and
    answers what the terminal shows and pytest's exit code. pytest's own clock is the scene clock."""
    mock, clock = scene_time(scene)
    monkeypatch.setattr(portwright, "open", lambda selector=None: mock.open())
    monkeypatch.setattr(timing, "perf_counter", clock.clock)
    monkeypatch.setattr(timing, "time", clock.clock)
    monkeypatch.setenv("COLUMNS", "80")
    monkeypatch.chdir(EXAMPLES)
    monkeypatch.setattr(sys, "modules", dict(sys.modules))  # forget conftest and test_board afterwards
    capsys.readouterr()
    code = pytest.main(
        ["hil", "--portwright", "board", "-q"]
        + ["-p", "no:cacheprovider", "--color=no", "--junitxml", str(tmp_path / "report.xml")]
    )
    shown = capsys.readouterr().out
    return "$ uv run pytest hil --portwright board -q\n" + shown, code


def test_book_output_pytest_fixture(scene_time, monkeypatch, capsys, tmp_path):
    output, code = run_hil_tests("booting-board", scene_time, monkeypatch, capsys, tmp_path)
    assert code == 0, output
    report = (tmp_path / "report.xml").read_text()
    assert '<property name="peak_ma" value="620"' in report, report
    assert '<property name="energy_mwh"' in report, report
    check("advanced/pytest_fixture/pass.txt", output)


def test_hil_tests_fail_when_portwright_cuts_the_power(scene_time, monkeypatch, capsys, tmp_path):
    output, code = run_hil_tests("phone", scene_time, monkeypatch, capsys, tmp_path)
    assert code == pytest.ExitCode.TESTS_FAILED, output
    assert "Portwright cut the power: over_current" in output
