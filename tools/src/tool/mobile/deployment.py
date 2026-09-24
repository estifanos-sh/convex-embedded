from dataclasses import dataclass
import re
from typing import ClassVar

from tool.core.error import InvalidError


@dataclass(frozen=True, slots=True)
class Deployment:
    """The iOS deployment target every object an `otool -l` listing describes must not exceed."""

    COMMANDS: ClassVar[frozenset[str]] = frozenset({"LC_BUILD_VERSION", "LC_VERSION_MIN_IPHONEOS"})
    # A version compares as four components, so 15.1 and 15.1.0.0 are equal.
    COMPONENTS: ClassVar[int] = 4

    minimum: str

    @classmethod
    def version(cls, value: str) -> tuple[int, ...]:
        parts = tuple(int(part) for part in value.split("."))
        return parts + (0,) * (cls.COMPONENTS - len(parts))

    def check(self, listing: str) -> None:
        """Refuse an object in `listing` that targets an iOS newer than `minimum`."""
        current = "unknown object"
        deployment = False
        for line in listing.splitlines():
            if line.endswith(":"):
                current, deployment = line[:-1], False
                continue
            if command := re.match(r"^\s*cmd (LC_[A-Z0-9_]+)", line):
                deployment = command.group(1) in self.COMMANDS
                continue
            version = re.match(r"^\s*(?:minos|version) ([0-9]+(?:\.[0-9]+)*)$", line)
            if (
                deployment
                and version
                and self.version(version.group(1)) > self.version(self.minimum)
            ):
                what = f"{current}'s iOS target {version.group(1)}"
                raise InvalidError(
                    what=what,
                    expected=f"at most the package minimum {self.minimum}",
                )
