"""The type stubs against the extension module: every name of `_portwright.pyi` is there and the other way round, and
`portwright.aio` answers a future exactly where aio.pyi says so."""

import ast
import asyncio

import aio_stub
import pytest

import portwright
from portwright import _portwright, aio
from portwright.mock import MockDevice


def classes(path):
    """The classes of a stub without the exceptions, whose attributes are only on their instances."""
    body = ast.parse(path.read_text(encoding="utf-8")).body
    return {node.name: node for node in body if isinstance(node, ast.ClassDef) and not node.bases}


def attributes(node):
    return {n.target.id for n in node.body if isinstance(n, ast.AnnAssign)}


def methods(node):
    return {n.name for n in node.body if isinstance(n, ast.FunctionDef) and not n.name.startswith("_")}


def properties(node):
    """The properties of a class with their types."""
    return {
        n.name: ast.unparse(n.returns)
        for n in node.body
        if isinstance(n, ast.FunctionDef) and any(ast.unparse(d) == "property" for d in n.decorator_list)
    }


def public(cls):
    return {name for name in vars(cls) if not name.startswith("_")}


BLOCKING = classes(aio_stub.BLOCKING_STUB)
ASYNCIO = classes(aio_stub.AIO_STUB)


@pytest.mark.parametrize("name", BLOCKING)
def test_the_stub_has_every_member(name):
    node = BLOCKING[name]
    runtime = public(getattr(_portwright, name))
    # what asyncio calls in place of an assignment; aio.pyi has these
    setters = {f"set_{attribute}" for attribute in attributes(node)}
    in_stub = attributes(node) | methods(node)
    assert in_stub - runtime == set()
    assert runtime - in_stub - setters == set()


def test_the_stub_has_every_class():
    runtime = {
        name
        for name, value in vars(_portwright).items()
        if isinstance(value, type) and not issubclass(value, Exception)
    }
    assert runtime == set(BLOCKING)


def test_the_asyncio_stub_is_up_to_date():
    assert aio_stub.AIO_STUB.read_text(encoding="utf-8") == aio_stub.source(), "run tests/aio_stub.py"


def test_the_asyncio_module_has_the_names_of_its_stub():
    assert set(aio.__all__) == set(ASYNCIO) | set(aio_stub.FUNCTIONS)
    for name, node in ASYNCIO.items():
        assert methods(node) - public(getattr(aio, name)) == set(), name


def test_a_property_is_a_future_where_the_asyncio_stub_says_so():
    seen = set()

    def read(part):
        """The futures of `part` and of the parts below it."""
        name = type(part).__name__
        seen.add(name)
        futures = []
        for attribute, returns in properties(ASYNCIO[name]).items():
            value = getattr(part, attribute)
            is_future = isinstance(value, asyncio.Future)
            assert is_future == returns.startswith("Future["), f"{name}.{attribute}"
            if is_future:
                futures.append(value)
            elif returns in ASYNCIO:
                futures += read(value)
        return futures

    async def main():
        # the lab firmware has every part
        async with await MockDevice(variant="lab").open_async() as pw:
            return await asyncio.gather(*read(pw), return_exceptions=True)

    answers = asyncio.run(main())
    # VIO is off, so a plug pin has no level: an error of the dongle, never one of the binding
    unexpected = [a for a in answers if isinstance(a, BaseException) and not isinstance(a, portwright.DeviceError)]
    assert unexpected == []
    # the others are what a call answers, not a property
    assert set(ASYNCIO) - seen == {"CanBus", "Console", "I2cBus", "InputEvents", "Measuring", "MeterWatch", "PinEvents"}
