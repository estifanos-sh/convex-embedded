from dataclasses import dataclass
from enum import StrEnum
from typing import Any


class Reason(StrEnum):
    """Why an upgrade lane should look at a candidate, in the order the report lists them."""

    FEATURE = "feature"
    WORKAROUND = "workaround"
    HELD = "held"


@dataclass(frozen=True, slots=True, order=True)
class Candidate:
    """One place a moved release may simplify our code.

    A `feature` is a new feature whose notes name an identifier our source uses; a `workaround`
    is a comment of ours naming a moved package beside a marker (TODO, workaround, until); a
    `held` is an override, patch or exact pin, which an upgrade rechecks whatever moved.
    """

    reason: Reason
    # The moved packages it concerns; empty for a hold no moved package names.
    names: tuple[str, ...]
    text: str
    link: str = ""
    places: tuple[str, ...] = ()

    def encode(self) -> dict[str, Any]:
        return {
            "reason": self.reason.value,
            "names": list(self.names),
            "text": self.text,
            "link": self.link,
            "places": list(self.places),
        }
