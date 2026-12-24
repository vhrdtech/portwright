"""The type stub of `portwright.aio`, made from the blocking API's `_portwright.pyi`: the same classes, their calls and
values as futures.

    uv run python tests/aio_stub.py     # writes python/portwright/aio.pyi again

tests/test_stubs.py fails while the file is out of date.
"""

import ast
from pathlib import Path

PACKAGE = Path(__file__).parents[1] / "python" / "portwright"
BLOCKING_STUB = PACKAGE / "_portwright.pyi"
AIO_STUB = PACKAGE / "aio.pyi"
WIDTH = 120

HEADER = """\
# Types of portwright.aio, made from _portwright.pyi by tests/aio_stub.py: change that file, not this one.

import builtins
from asyncio import Future
from collections.abc import Iterable
from types import TracebackType
from typing import Literal

from pandas import DataFrame

"""

FUNCTIONS = ("list", "open")
"""The functions with an asyncio form, in the stub's order."""

CLASSES = {
    "Adc",
    "CanBus",
    "CanPort",
    "CanPorts",
    "Console",
    "Dongle",
    "Gpio",
    "Header",
    "HeaderPins",
    "I2c",
    "I2cBus",
    "InputEvents",
    "Inputs",
    "Leds",
    "Measuring",
    "Meter",
    "MeterWatch",
    "Pd",
    "Pin",
    "PinEvents",
    "PlugPins",
    "Power",
    "Sbu",
    "Settings",
    "Swd",
    "UartPort",
    "Uarts",
    "Usb",
    "Vio",
}
"""The classes that talk to the dongle. Every other one is a value, the same in both APIs."""

PLAIN = {
    ("CanBus", "close"),
    ("CanBus", "lost"),
    ("Console", "close"),
    ("Console", "dropped"),
    ("Console", "log"),
    ("Console", "log_bytes"),
    ("Console", "lost"),
    ("Dongle", "entry"),
    ("Dongle", "serial"),
    ("I2c", "header"),
    ("I2c", "plug"),
    ("InputEvents", "close"),
    ("Measuring", "result"),
    ("Meter", "measuring"),
    ("MeterWatch", "close"),
    ("Pin", "name"),
    ("PinEvents", "close"),
}
"""Members that answer without the dongle, so there is nothing to await. A property that is one of [CLASSES] is too."""

ASYNC_WITH = {"Dongle", "Measuring"}
"""Context managers whose exit talks to the dongle; the others only stop listening, with a plain `with`."""


def _is_property(fn):
    return any(isinstance(d, ast.Name) and d.id == "property" for d in fn.decorator_list)


def _def(text, fn, name, returns, indent):
    """`fn` as `name` answering `returns`, on one line or, where that is too long, one argument a line."""
    every = fn.args
    defaults = [None] * (len(every.args) - len(every.defaults)) + every.defaults
    parts = [_argument(text, *pair) for pair in zip(every.args, defaults, strict=True)]
    if every.kwonlyargs:
        parts.append("*")
        parts += [_argument(text, *pair) for pair in zip(every.kwonlyargs, every.kw_defaults, strict=True)]
    line = f"{indent}def {name}({', '.join(parts)}) -> {returns}: ..."
    if len(line) <= WIDTH:
        return line
    body = "".join(f"{indent}    {part},\n" for part in parts)
    return f"{indent}def {name}(\n{body}{indent}) -> {returns}: ..."


def _argument(text, arg, default):
    if arg.annotation is None:
        return arg.arg
    annotated = f"{arg.arg}: {text(arg.annotation)}"
    return annotated if default is None else f"{annotated} = {text(default)}"


def _attribute(text, node, setter):
    """A value that can be assigned: read with `await`, written with its `set_` method, which `setter` adds."""
    name, kind = node.target.id, text(node.annotation)
    lines = ["    @property", f"    def {name}(self) -> Future[{kind}]: ..."]
    if setter:
        lines.append(f"    def set_{name}(self, value: {kind}, /) -> Future[None]: ...")
    return lines


def _method(text, cls, fn):
    returns = text(fn.returns)
    awaited = f"Future[{returns}]"
    name = fn.name
    asyncio_name = name.replace("__", "__a", 1)
    if name == "__iter__":
        return [_def(text, fn, asyncio_name, returns, "    ")]
    if name == "__next__" or (name in ("__enter__", "__exit__") and cls in ASYNC_WITH):
        return [_def(text, fn, asyncio_name, awaited, "    ")]
    lines = ["    @property"] if _is_property(fn) else []
    plain = (cls, name) in PLAIN or name in ("__enter__", "__exit__") or (_is_property(fn) and returns in CLASSES)
    return [*lines, _def(text, fn, name, returns if plain else awaited, "    ")]


def _class(text, node):
    lines = [f"class {node.name}:"]
    methods = {member.name for member in node.body if isinstance(member, ast.FunctionDef)}
    for member in node.body:
        if isinstance(member, ast.AnnAssign):
            lines += _attribute(text, member, setter=f"set_{member.target.id}" not in methods)
        elif isinstance(member, ast.FunctionDef):
            lines += _method(text, node.name, member)
    return "\n".join(lines)


def _named(nodes):
    """The names used in `nodes`."""
    return {n.id for node in nodes for n in ast.walk(node) if isinstance(n, ast.Name)}


def source():
    """The text of aio.pyi."""
    blocking = BLOCKING_STUB.read_text(encoding="utf-8")
    body = ast.parse(blocking).body

    def text(node):
        return ast.get_source_segment(blocking, node)

    functions = [n for n in body if isinstance(n, ast.FunctionDef) and n.name in FUNCTIONS]
    classes = [n for n in body if isinstance(n, ast.ClassDef) and n.name in CLASSES]
    defined = {n.name for n in body if isinstance(n, ast.ClassDef)}
    defined |= {t.id for n in body if isinstance(n, ast.Assign) for t in n.targets}
    values = sorted((_named([*functions, *classes]) & defined) - CLASSES)
    imports = "from ._portwright import (\n" + "".join(f"    {name},\n" for name in values) + ")\n"
    functions = [_def(text, fn, fn.name, f"Future[{text(fn.returns)}]", "") for fn in functions]
    classes = [_class(text, node) for node in classes]
    return HEADER + imports + "\n" + "\n".join(functions) + "\n\n" + "\n\n".join(classes) + "\n"


if __name__ == "__main__":
    AIO_STUB.write_text(source(), encoding="utf-8")
