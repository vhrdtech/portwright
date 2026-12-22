"""Find the highest current of a board while it starts: watch the meter until the board's console says it is idle.

Run it with the board on Portwright's plug: `uv run boot_current.py`. The book's page "Python in full" shows it, and
portwright-py/tests/test_book_advanced_python.py runs it on the mock.
"""

# --8<-- [start:main]
import asyncio

from portwright import aio


async def main(pw):
    await pw.vio.set_level(3.3)
    with await pw.uart.plug.open() as console, await pw.meter.watch(interval=0.01) as readings:
        idle = console.expect("app: idle")  # waits from now on, beside the lines below
        await pw.power.on(trip=1.0)
        peak = 0.0
        async for reading in readings:
            peak = max(peak, reading.current)
            if idle.done():
                break
        print(f"{await idle!r} after a peak of {peak:.2f} A")
    await pw.power.off()
    return peak
# --8<-- [end:main]


async def run():
    async with await aio.open() as pw:
        await main(pw)


if __name__ == "__main__":
    asyncio.run(run())
