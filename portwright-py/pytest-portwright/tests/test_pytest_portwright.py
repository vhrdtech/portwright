"""pytest-portwright against the mock's booting board: pytester runs example test files with the plugin."""

import pytest

CONFTEST = """
import pytest
from portwright.mock import MockDevice

MOCK = MockDevice(scene="booting-board")

@pytest.fixture(scope="session")
def portwright_device():
    return MOCK
"""

INI = """
[pytest]
portwright_off_s = 0
portwright_vio = 3.3
junit_family = xunit1
"""


@pytest.fixture
def bench(pytester):
    """pytester with the booting board in place of a dongle."""
    pytester.makeconftest(CONFTEST)
    pytester.makeini(INI)
    return pytester


def test_dut_is_powered_and_the_report_has_its_totals(bench):
    bench.makepyfile(
        """
        def test_boots(dut):
            assert dut.power.state.on
            dut.console.expect("app: idle")
            assert "radio: ready" in dut.console.log
            assert dut.meter.totals().peak_current > 0.5

        def test_console_comes_back_after_the_power_cycle(dut):
            dut.console.expect("boot: image ok")
        """
    )
    result = bench.runpytest("-v", "--portwright-uart", "115200 8N1", "--junitxml", "report.xml")
    result.assert_outcomes(passed=2)
    result.stdout.re_match_lines([r".*::test_boots PASSED \[\d+(\.\d+)? mWh, peak 6\d\d mA\].*"])
    report = (bench.path / "report.xml").read_text()
    assert report.count('<property name="peak_ma"') == 2
    assert report.count('<property name="energy_mwh"') == 2


def test_quiet_runs_print_no_totals(bench):
    bench.makepyfile("def test_one(dut):\n    pass\n")
    result = bench.runpytest()
    result.assert_outcomes(passed=1)
    result.stdout.no_fnmatch_line("*mWh*")


def test_dut_holds_the_lock_and_turns_the_power_off(bench):
    bench.makepyfile(
        """
        import portwright
        import pytest
        from conftest import MOCK

        def test_locked(dut):
            with pytest.raises(portwright.Locked):
                MOCK.lock()

        def test_off_after_the_test():
            assert MOCK.plug_vbus_mode.mode == "off"
        """
    )
    bench.runpytest().assert_outcomes(passed=2)


def test_a_failed_test_shows_the_console(bench):
    bench.makepyfile(
        """
        def test_fails(dut):
            dut.console.expect("app: idle")
            assert False, "board said the wrong thing"
        """
    )
    result = bench.runpytest("--portwright-uart", "115200")
    result.assert_outcomes(failed=1)
    result.stdout.fnmatch_lines(["*- portwright console -*", "*radio: ready, channel 11*"])


def test_the_console_is_off_without_the_option(bench):
    bench.makepyfile("def test_console(dut):\n    dut.console\n")
    result = bench.runpytest()
    result.assert_outcomes(failed=1)
    result.stdout.fnmatch_lines(["*the console is off: run pytest with --portwright-uart BAUD*"])


def test_a_trip_fails_the_test(bench):
    bench.makepyfile(
        """
        import pytest

        @pytest.mark.portwright(trip=0.2)
        def test_inrush(dut):
            for _ in dut.meter.watch(interval=0.1, count=5):
                pass

        @pytest.mark.portwright(trip=0.2)
        def test_boot(dut):
            dut.console.expect("app: idle", timeout=0.5)
        """
    )
    result = bench.runpytest("-v", "--portwright-uart", "115200")
    result.assert_outcomes(failed=2)
    result.stdout.fnmatch_lines(
        [
            "*::test_inrush FAILED*",
            "*::test_boot FAILED*",
            "*_ test_inrush _*",
            "*Portwright cut the power: over_current",
            "*_ test_boot _*",
            "*Timeout: no line matched `app: idle`*",
            "*- portwright power -*",
            "Portwright cut the power: over_current",
        ]
    )


def test_the_marker_sets_the_trip_limit(bench):
    bench.makepyfile(
        """
        import pytest
        from conftest import MOCK

        @pytest.mark.portwright(trip=None, off=0)
        def test_no_guard(dut):
            assert MOCK.plug_vbus_mode.mode == "on"

        def test_guard(dut):
            assert MOCK.plug_vbus_mode.mode == "auto"
            assert MOCK.plug_vbus_mode.max_current == 1.0
        """
    )
    bench.runpytest().assert_outcomes(passed=2)


def test_mock_runs_the_tests_on_the_simulated_board(pytester):
    pytester.makeini(INI)
    pytester.makepyfile(
        """
        import time

        def test_idle_current(dut):
            time.sleep(1.5)
            assert 0.035 < dut.meter.read().current < 0.060

        def test_boots(dut):
            dut.console.expect("app: idle")
        """
    )
    result = pytester.runpytest("-v", "--portwright-mock", "booting-board", "--portwright-uart", "115200")
    result.assert_outcomes(passed=2)
    result.stdout.fnmatch_lines(["*test_idle_current PASSED [[]* mWh, peak 6?? mA[]]*"])


@pytest.mark.parametrize(
    ("args", "orientation"),
    [([], "auto"), (["-o", "portwright_orientation=swapped"], "swapped"), (["--portwright-orientation", "normal"], "normal")],
)
def test_the_orientation_is_set_for_the_session_and_put_back(bench, args, orientation):
    bench.makeconftest(
        CONFTEST
        + """
@pytest.fixture(scope="session", autouse=True)
def after_the_session():
    yield
    with MOCK.open() as dongle:
        print("orientation after the session:", dongle.orientation)
"""
    )
    bench.makepyfile(f"def test_one(dut):\n    assert dut.dongle.orientation == {orientation!r}\n")
    result = bench.runpytest("-s", *args)
    result.assert_outcomes(passed=1)
    result.stdout.fnmatch_lines(["*orientation after the session: auto*"])


def test_vio_is_set_for_the_session_and_put_back(bench):
    bench.makeconftest(
        CONFTEST
        + """
@pytest.fixture(scope="session", autouse=True)
def after_the_session():
    yield
    with MOCK.open() as dongle:
        print("VIO after the session:", dongle.vio.level)
"""
    )
    bench.makepyfile("def test_one(dut):\n    assert dut.dongle.vio.level == 1.8\n")
    result = bench.runpytest("-s", "--portwright-vio", "1.8")
    result.assert_outcomes(passed=1)
    result.stdout.fnmatch_lines(["*VIO after the session: 0.0*"])


def test_a_console_without_vio_says_what_to_set(bench):
    bench.makepyfile("def test_one(dut):\n    pass\n")
    result = bench.runpytest("--portwright-uart", "115200", "-o", "portwright_vio=")
    result.assert_outcomes(errors=1)
    result.stdout.fnmatch_lines(["*set `vio.level`*"])


@pytest.mark.parametrize(
    ("args", "message"),
    [
        (["--portwright-mock", "lab"], "*--portwright-mock 'lab': no such scene; scenes: *booting-board*"),
        (["--portwright-mock", "phone", "--portwright", "1"], "*--portwright-mock replaces the dongle*"),
        (["--portwright-uart", "fast"], "*--portwright-uart 'fast': give a baud rate*"),
        (["-o", "portwright_trip_a=lots"], "*portwright_trip_a = 'lots': a current in A, or 'none'*"),
        (["-o", "portwright_off_s=-1"], "*portwright_off_s = '-1': must not be negative*"),
        (["--portwright-vio", "high"], "*portwright_vio = 'high': a level in V*"),
        (["-o", "portwright_orientation=up"], "*portwright_orientation = 'up': one of auto, normal, swapped*"),
    ],
)
def test_bad_settings_are_usage_errors(bench, args, message):
    bench.makepyfile("def test_one(dut):\n    pass\n")
    result = bench.runpytest(*args)
    assert result.ret == pytest.ExitCode.USAGE_ERROR
    result.stderr.fnmatch_lines([message])


def test_a_bad_marker_is_an_error(bench):
    bench.makepyfile(
        """
        import pytest

        @pytest.mark.portwright(limit=1)
        def test_one(dut):
            pass
        """
    )
    result = bench.runpytest()
    result.assert_outcomes(errors=1)
    result.stdout.fnmatch_lines(["*takes only trip= and off=*"])
