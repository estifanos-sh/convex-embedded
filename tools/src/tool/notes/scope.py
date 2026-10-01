from enum import StrEnum


class Scope(StrEnum):
    """What `tool update` moves, in the order it moves them and the report lists them."""

    RUST = "rust"
    PACKAGE = "package"
    DEMOS = "demos"
    TOOLS = "tools"
