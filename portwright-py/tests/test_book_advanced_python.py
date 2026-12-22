"""The Python outputs and tests of the book's page "Python in full" (docs/advanced/python_in_full.md), in
docs/generated/advanced/python_in_full/."""

import asyncio

import boot_current
import errors
import trip_finder
from book_outputs import check
from test_book_basic_scripting import uv_run

# --8<-- [start:fixture]
import pytest
from portwright.mock import MockDevice


@pytest.fixture
def board():
    """A simulated dongle with a board on its plug that has not started yet."""
    mock = MockDevice(scene="booting-board")
    with mock.open() as pw:
        yield mock, pw


def test_a_cycle_restarts_the_board(board):
    mock, pw = board
    pw.power.on(trip=1.0)
    mock.advance(2.0)  # two seconds of the simulated board's time
    assert pw.power.cycle(off=0.5).on
    assert mock.vbus_cycles == 1
    assert mock.plug_vbus_mode.max_current == 1.0
# --8<-- [end:fixture]


def test_trip_finder_leaves_the_power_off(board):
    _, pw = board
    trip_finder.main(pw)
    assert pw.power.state.state == "off"


def test_boot_current_sees_the_start_and_leaves_the_power_off():
    async def run():
        async with await MockDevice(scene="booting-board").open_async() as pw:
            assert 0.05 < await boot_current.main(pw) < 1.0
            assert (await pw.power.state).state == "off"

    asyncio.run(run())


def outputs():
    with MockDevice(scene="booting-board").open() as pw:
        trip = uv_run("trip_finder.py", trip_finder.main, pw)
    with MockDevice(scene="booting-board").open() as pw:
        refused = uv_run("errors.py", errors.main, pw)
    return trip, refused


def test_book_output_python_in_full():
    trip, refused = outputs()
    assert (trip, refused) == outputs(), "two mocks print the same"
    check("advanced/python_in_full/trip_finder.txt", trip)
    check("advanced/python_in_full/errors.txt", refused)
