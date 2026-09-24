class ToolError(Exception):
    """A step that cannot continue; the CLI prints it and exits non-zero."""


class MissingError(ToolError):
    """Something a step needs is absent: a file, an artifact, a tool or a setting."""

    def __init__(self, *, what: object, fix: str | None = None) -> None:
        super().__init__(f"missing {what}" + (f"; {fix}" if fix else ""))


class FailureError(ToolError):
    """A process or step ran and did not succeed."""

    def __init__(self, *, what: str, code: int | None = None, detail: str | None = None) -> None:
        outcome = "failed" if code is None else f"exited {code}"
        super().__init__(f"{what} {outcome}" + (f": {detail}" if detail else ""))


class InvalidError(ToolError):
    """A value, whether an argument, a setting or a file's contents, is not one the step accepts."""

    def __init__(self, *, what: str, expected: str, received: object = None) -> None:
        received = "" if received is None else f"; received {received}"
        super().__init__(f"{what} must be {expected}{received}")


class MismatchError(ToolError):
    """Two things that must agree do not."""

    def __init__(self, *, what: str, expected: object, found: object) -> None:
        super().__init__(f"{what} is {found}; expected {expected}")


class RefusalError(ToolError):
    """The step will not act on the state it found."""

    def __init__(self, *, action: str, reason: str) -> None:
        super().__init__(f"refusing to {action}: {reason}")


class OutcomeError(ToolError):
    """The problems a finished step's outcome reported, one per line."""

    def __init__(self, *, problems: tuple[str, ...]) -> None:
        super().__init__("\n".join(problems))
