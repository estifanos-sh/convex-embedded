from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Scoring:
    """One mutants run: the mutants it scored and those every pass missed."""

    scored: tuple[str, ...]
    missed: tuple[str, ...]
