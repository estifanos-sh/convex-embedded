from enum import StrEnum


class Kind(StrEnum):
    """Where a moved dependency comes from, which decides where its notes are read."""

    NPM = "npm"
    CRATE = "crate"
    PYPI = "pypi"
    NIGHTLY = "nightly"
