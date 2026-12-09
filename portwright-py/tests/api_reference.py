"""The book's Python API reference: Markdown for docs/reference/python_api.md, from the module's type stub (names,
signatures, types, order) and its runtime docstrings (the Rust doc comments of portwright-py/src).

    from api_reference import markdown
    check("reference/python_api.inc", markdown())
"""

import ast
import inspect
from pathlib import Path

import portwright
from portwright import _portwright

STUB = Path(_portwright.__file__).with_name("_portwright.pyi")
EXCEPTIONS_HEADING = "Exceptions"
# Classes that carry no calls of their own and read better as one table.
HIDDEN = {"MockDevice"}


def _doc(obj, stub_doc=None):
    text = inspect.getdoc(obj) if obj is not None else None
    return " ".join((text or stub_doc or "").split())


def _annotation(node):
    return ast.unparse(node) if node is not None else None


def _signature(fn):
    args = ast.unparse(fn.args)
    if args.startswith("self, "):
        args = args[len("self, "):]
    elif args == "self":
        args = ""
    returns = f" -> {_annotation(fn.returns)}" if fn.returns is not None else ""
    return f"{fn.name}({args}){returns}"


def _is(fn, decorator):
    return any(isinstance(d, ast.Name) and d.id == decorator for d in fn.decorator_list) or any(
        isinstance(d, ast.Attribute) and d.attr == decorator for d in fn.decorator_list
    )


def _member_lines(cls_node, cls):
    """Attributes, properties, then methods of one class, each as a bullet with its docs."""
    out = []
    body = cls_node.body
    for index, node in enumerate(body):
        if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            name = node.target.id
            stub_doc = None
            if index + 1 < len(body) and isinstance(body[index + 1], ast.Expr):
                value = body[index + 1].value
                if isinstance(value, ast.Constant) and isinstance(value.value, str):
                    stub_doc = inspect.cleandoc(value.value)
            doc = _doc(getattr(cls, name, None), stub_doc)
            out.append((f"{name}: {_annotation(node.annotation)}", doc, "attribute"))
        elif isinstance(node, ast.FunctionDef):
            if node.name == "__init__":
                continue
            member = getattr(cls, node.name, None)
            if _is(node, "property"):
                out.append((f"{node.name}: {_annotation(node.returns)}", _doc(member), "property"))
            elif node.name.startswith("__") and node.name not in {"__enter__", "__iter__", "__next__"}:
                continue
            elif node.name in {"__enter__", "__iter__", "__next__"}:
                continue
            else:
                prefix = "static " if _is(node, "staticmethod") else ""
                out.append((prefix + _signature(node), _doc(member), "method"))
    return out


def markdown():
    tree = ast.parse(STUB.read_text())
    classes = [n for n in tree.body if isinstance(n, ast.ClassDef)]
    functions = [n for n in tree.body if isinstance(n, ast.FunctionDef)]
    lines = []

    lines += ["## Functions", ""]
    for fn in functions:
        lines += [f"### `{_signature(fn)}`", "", _doc(getattr(portwright, fn.name)), ""]

    error_names = {"Error"}
    changed = True
    while changed:
        changed = False
        for c in classes:
            if c.name not in error_names and any(isinstance(b, ast.Name) and b.id in error_names for b in c.bases):
                error_names.add(c.name)
                changed = True
    lines += [f"## {EXCEPTIONS_HEADING}", "", "| Exception | Raised when |", "|---|---|"]
    for c in classes:
        if c.name in error_names:
            base = next((b.id for b in c.bases if isinstance(b, ast.Name)), "Exception")
            doc = _doc(getattr(portwright, c.name)).replace("\n", " ")
            if doc.startswith("Common base class"):
                doc = ""
            lines.append(f"| `{c.name}` | {doc} Subclass of `{base}`. |")
    lines.append("")

    lines += ["## Classes", ""]
    for c in classes:
        if c.name in error_names or c.name in HIDDEN:
            continue
        cls = getattr(portwright, c.name, None) or getattr(_portwright, c.name)
        lines += [f"### `{c.name}`", "", _doc(cls), ""]
        init = next((n for n in c.body if isinstance(n, ast.FunctionDef) and n.name == "__init__"), None)
        if init is not None:
            lines += [f"Constructor: `{c.name}({ast.unparse(init.args).removeprefix('self, ')})`", ""]
        for title, doc, kind in _member_lines(c, cls):
            lines.append(f"- `{title}` ({kind}): {doc}" if doc else f"- `{title}` ({kind})")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"
