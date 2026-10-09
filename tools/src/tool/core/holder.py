from dataclasses import dataclass, replace
import os
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Mapping, Sequence

# Set by `Session` for every command it runs, so a lock's holder can name the command that took it.
COMMAND = "CONVEX_EMBEDDED_COMMAND"


@dataclass(frozen=True, slots=True)
class Holder:
    """Who holds a lock (the landing lock, the dev lease), as its holder wrote it."""

    pid: int
    lane: str
    command: str
    since: float

    @classmethod
    def decode(cls, fields: Mapping[str, object]) -> Holder:
        pid, since = fields.get("pid"), fields.get("since")
        return cls(
            pid if isinstance(pid, int) else 0,
            str(fields.get("lane", "?")),
            str(fields.get("command", "?")),
            float(since) if isinstance(since, int | float) else 0.0,
        )

    def verified(self, owners: Sequence[tuple[int, str]]) -> Holder:
        """Return this holder as the processes with its lock open confirm or correct it.

        With no process listed (no `lsof`, or one it cannot see), a live recorded pid stands.
        """
        alive = self.pid > 0 and self.running(self.pid)
        if alive and (not owners or any(pid == self.pid for pid, _ in owners)):
            return self
        reason = f"recorded pid {self.pid} " + ("no longer holds it" if alive else "exited")
        if not owners:
            return replace(self, lane="unknown holder", command=reason)
        pid, command = owners[0]
        return replace(self, pid=pid, lane="unknown holder", command=f"{command}; {reason}")

    @staticmethod
    def running(pid: int) -> bool:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        return True
