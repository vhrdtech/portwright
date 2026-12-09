"""The book's Python outputs: docs/generated/ files checked here, written again by `just book-outputs`."""

from api_reference import markdown
from book_outputs import check


def test_book_output_python_api():
    check("reference/python_api.inc", markdown())
