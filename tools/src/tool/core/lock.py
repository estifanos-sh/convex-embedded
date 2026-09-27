import contextlib
from dataclasses import dataclass
import fcntl
import json
import os
from typing import TYPE_CHECKING, Literal, overload

from tool.core.error import MissingError

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Lock:
    """An `flock` on one file.

    The kernel drops it when every descriptor to it closes, so a holder that exits, crashes or is
    killed never leaves it held.
    """

    path: Path
    descriptor: int

    @overload
    @classmethod
    def open(cls, path: Path, *, shared: bool = False, block: Literal[True] = True) -> Lock: ...

    @overload
    @classmethod
    def open(cls, path: Path, *, shared: bool = False, block: Literal[False]) -> Lock | None: ...

    @classmethod
    def open(cls, path: Path, *, shared: bool = False, block: bool = True) -> Lock | None:
        """Take the lock; `None` when `block` is false and another process holds it."""
        descriptor = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
        mode = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
        try:
            fcntl.flock(descriptor, mode | (0 if block else fcntl.LOCK_NB))
        except BlockingIOError:
            os.close(descriptor)
            return None
        return cls(path, descriptor)

    def write(self, fields: Mapping[str, object]) -> None:
        """Describe the holder in the file; the text means nothing once the lock is free."""
        os.ftruncate(self.descriptor, 0)
        os.pwrite(self.descriptor, json.dumps(fields).encode(), 0)

    @classmethod
    def holder(cls, path: Path) -> dict[str, object] | None:
        """Return what the process holding the lock wrote, or `None` when no process holds it."""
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

    @classmethod
    def owners(cls, shell: Shell, paths: list[Path]) -> dict[str, list[tuple[int, str]]]:
        """Return, by file name, each process with one of `paths` open, and its command name.

        What a holder wrote names the process that took the lock, but its descriptor can outlive
        it in a child that inherited it; the open descriptors name who holds it now.
        """
        try:
            listed = shell.capture("lsof", "-F", "pcn", "--", *paths).stdout
        except MissingError:
            return {}
        found: dict[str, list[tuple[int, str]]] = {}
        pid, command = 0, "?"
        for line in listed.splitlines():
            field, value = line[:1], line[1:]
            if field == "p":
                pid, command = int(value), "?"
            elif field == "c":
                command = value
            elif field == "n":
                found.setdefault(value.rsplit("/", 1)[-1], []).append((pid, command))
        return found

    def close(self) -> None:
        os.close(self.descriptor)
