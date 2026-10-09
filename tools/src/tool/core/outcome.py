from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.core.error import OutcomeError

if TYPE_CHECKING:
    from tool.core.tally import Tally


@dataclass(frozen=True, slots=True)
class Outcome:
    """A step's result: the bench tests it ran, if it ran any, and why it failed, if it did."""

    tally: Tally | None = None
    problems: tuple[str, ...] = ()

    @property
    def ok(self) -> bool:
        return not self.problems

    def __add__(self, other: Outcome) -> Outcome:
        tallies = [tally for tally in (self.tally, other.tally) if tally is not None]
        tally = sum(tallies[1:], tallies[0]) if tallies else None
        return Outcome(tally, self.problems + other.problems)

    def raise_problems(self) -> None:
        if self.problems:
            raise OutcomeError(problems=self.problems)
