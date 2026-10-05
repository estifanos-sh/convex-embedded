type Fact = tuple[str, str]


class ToolError(Exception):
    """A step that cannot continue; the CLI shows it and exits non-zero.

    `facts` name its parts (what, expected, received, fix) for the error panel; the message alone
    is what logs and reports keep.
    """

    def __init__(self, message: str, facts: tuple[Fact, ...] = ()) -> None:
        super().__init__(message)
        self.facts = facts


class MissingError(ToolError):
    """Something a step needs is absent: a file, an artifact, a tool or a setting."""

    def __init__(self, *, what: object, fix: str | None = None) -> None:
        super().__init__(
            f"missing {what}" + (f"; {fix}" if fix else ""),
            (("missing", str(what)), *((("fix", fix),) if fix else ())),
        )


class FailureError(ToolError):
    """A process or step ran and did not succeed."""

    def __init__(self, *, what: str, code: int | None = None, detail: str | None = None) -> None:
        outcome = "failed" if code is None else f"exited {code}"
        super().__init__(
            f"{what} {outcome}" + (f": {detail}" if detail else ""),
            (("what", what), ("outcome", outcome), *((("detail", detail),) if detail else ())),
        )


class InvalidError(ToolError):
    """A value, whether an argument, a setting or a file's contents, is not one the step accepts."""

    def __init__(self, *, what: str, expected: str, received: object = None) -> None:
        facts: tuple[Fact, ...] = (("what", what), ("expected", expected))
        if received is not None:
            facts = (*facts, ("received", str(received)))
        suffix = "" if received is None else f"; received {received}"
        super().__init__(f"{what} must be {expected}{suffix}", facts)


class MismatchError(ToolError):
    """Two things that must agree do not."""

    def __init__(self, *, what: str, expected: object, found: object) -> None:
        super().__init__(
            f"{what} is {found}; expected {expected}",
            (("what", what), ("expected", str(expected)), ("received", str(found))),
        )


class RefusalError(ToolError):
    """The step will not act on the state it found."""

    def __init__(self, *, action: str, reason: str, fix: str | None = None) -> None:
        super().__init__(
            f"refusing to {action}: {reason}" + (f"; {fix}" if fix else ""),
            (("refused", action), ("because", reason), *((("fix", fix),) if fix else ())),
        )


class ConflictError(RefusalError):
    """A stack stopped at a lane that conflicts by hand with what it was stacked onto."""

    def __init__(self, *, lane: str, action: str, reason: str, fix: str) -> None:
        super().__init__(action=action, reason=reason, fix=fix)
        self.lane = lane


class OutcomeError(ToolError):
    """The problems a finished step's outcome reported, one per line."""

    def __init__(self, *, problems: tuple[str, ...]) -> None:
        super().__init__("\n".join(problems), tuple(("problem", problem) for problem in problems))
