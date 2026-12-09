"""The host lock of a dongle (CORE-8) from Python, against the mock."""

import os

import pytest

import portwright
from portwright.mock import MockDevice


@pytest.fixture(autouse=True)
def lock_dir(tmp_path, monkeypatch):
    """Lock files in a folder of the test: no state of the PC, no other test's locks."""
    monkeypatch.setenv("PORTWRIGHT_LOCK_DIR", str(tmp_path))
    monkeypatch.delenv("PORTWRIGHT_LOCKED", raising=False)


def test_a_held_mock_refuses_a_second_job_naming_the_holder():
    mock = MockDevice()
    with mock.lock(label="nightly job"):
        with pytest.raises(portwright.Locked) as e:
            mock.lock(label="second")
    assert "`nightly job`" in str(e.value)
    assert e.value.holder is not None and "nightly job" in e.value.holder
    assert e.value.serial.startswith("py_")


def test_released_lock_can_be_taken_again():
    mock = MockDevice()
    lock = mock.lock()
    lock.release()
    lock.release()
    with mock.lock():
        pass


def test_open_is_refused_while_a_job_holds_the_dongle_and_goes_through_after():
    mock = MockDevice()
    with mock.lock(label="job"):
        # the job sets PORTWRIGHT_LOCKED for what it starts: this is another process, which does not have it
        held = os.environ.pop("PORTWRIGHT_LOCKED")
        try:
            with pytest.raises(portwright.Locked):
                mock.open(lock_wait=0.0)
        finally:
            os.environ["PORTWRIGHT_LOCKED"] = held
        # a script of the job itself opens it
        with mock.open(lock_wait=0.0) as pw:
            assert pw.info().variant == "Main"
    with mock.open(lock_wait=0.0) as pw:
        assert pw.info().variant == "Main"


def test_the_lock_hands_its_name_to_what_the_job_starts_and_takes_it_back():
    mock = MockDevice()
    assert "PORTWRIGHT_LOCKED" not in os.environ
    with mock.lock() as lock:
        assert os.environ["PORTWRIGHT_LOCKED"] == lock.serial
    assert "PORTWRIGHT_LOCKED" not in os.environ


def test_open_holds_the_dongle_shared_until_it_is_closed():
    mock = MockDevice()
    pw = mock.open(lock_wait=0.0)
    with pytest.raises(portwright.Locked) as e:
        mock.lock()
    assert e.value.holder is None
    pw.close()
    mock.lock().release()


def test_another_mock_is_free():
    with MockDevice().lock():
        MockDevice().lock().release()
