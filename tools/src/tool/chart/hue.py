from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

from tool.suite.linear import Linear

if TYPE_CHECKING:
    from tool.theme.palette import Palette


@dataclass(frozen=True, slots=True)
class Hue:
    """The series colour each bench subject wears, fixed per subject so no filter repaints one.

    A durability variant (`indexeddb-strict`) wears its store's colour, and the floor the muted
    ink: it is the reference every contender is read against, not a contender.
    """

    ORDER: ClassVar[tuple[str, ...]] = (
        "embedded",
        "lsm-engine",
        "indexeddb",
        "turso",
        "embedded-dev",
    )

    palette: Palette

    @classmethod
    def slot(cls, subject: str) -> int | None:
        """Return the subject's place in the series order, `None` for the floor."""
        if subject in Linear.FLOORS:
            return None
        if subject in cls.ORDER:
            return cls.ORDER.index(subject)
        family = next((name for name in cls.ORDER if subject.startswith(f"{name}-")), None)
        return cls.ORDER.index(family) if family is not None else len(cls.ORDER)

    @classmethod
    def variant(cls, subject: str) -> bool:
        """Whether the subject is a variant of a store, sharing that store's colour."""
        return subject not in cls.ORDER and any(subject.startswith(f"{n}-") for n in cls.ORDER)

    @classmethod
    def css(cls, subject: str) -> str:
        """Return the class the HTML report colours the subject's marks by."""
        slot = cls.slot(subject)
        return "floor" if slot is None else f"s{slot}"

    def of(self, subject: str) -> str:
        slot = self.slot(subject)
        series = self.palette.series
        return self.palette.muted if slot is None else series[min(slot, len(series) - 1)]
