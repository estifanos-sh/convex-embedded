import contextlib
import fcntl
import json
import os
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class Lock:
    """An `flock` on one file. The kernel drops it when every descriptor to it closes, so a holder
    that exits, crashes or is killed never leaves it held."""

    path: Path
    descriptor: int

    @classmethod
    def open(cls, path: Path, shared: bool = False, block: bool = True) -> Lock | None:
        """The lock, or `None` when `block` is false and another process holds it."""
        descriptor = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
        mode = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
        try:
            fcntl.flock(descriptor, mode | (0 if block else fcntl.LOCK_NB))
        except BlockingIOError:
            os.close(descriptor)
            return None
        return cls(path, descriptor)

    def write(self, fields: Mapping[str, object]) -> None:
        """Describes the holder in the file; the text means nothing once the lock is free."""
        os.ftruncate(self.descriptor, 0)
        os.pwrite(self.descriptor, json.dumps(fields).encode(), 0)

    @classmethod
    def holder(cls, path: Path) -> dict[str, object] | None:
        """What the process holding the lock wrote, or `None` when no process holds it."""
        if not path.exists():
            return None
        free = cls.open(path, shared=True, block=False)
        if free is not None:
            free.close()
            return None
        with contextlib.suppress(OSError, ValueError):
            fields = json.loads(path.read_text())
            if isinstance(fields, dict):
                return fields
        return {}

    def close(self) -> None:
        os.close(self.descriptor)
