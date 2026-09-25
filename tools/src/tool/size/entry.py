from dataclasses import dataclass
import gzip
from typing import TYPE_CHECKING

import brotli

if TYPE_CHECKING:
    from collections.abc import Iterable
    from pathlib import Path

KIBIBYTE = 1024


@dataclass(frozen=True, slots=True)
class Entry:
    """One shipped file's size: raw, gzip -9 and brotli q11."""

    brotli: int
    gzip: int
    path: str
    raw: int

    @classmethod
    def open(cls, package: Path, file: Path) -> Entry:
        return cls.measure(file.relative_to(package).as_posix(), file.read_bytes())

    @classmethod
    def measure(cls, path: str, data: bytes) -> Entry:
        return cls(
            brotli=len(brotli.compress(data, quality=11)),
            gzip=len(gzip.compress(data, compresslevel=9, mtime=0)),
            path=path,
            raw=len(data),
        )

    @classmethod
    def total(cls, entries: Iterable[Entry], name: str) -> Entry:
        unique = {entry.path: entry for entry in entries}.values()
        return cls(
            sum(entry.brotli for entry in unique),
            sum(entry.gzip for entry in unique),
            name,
            sum(entry.raw for entry in unique),
        )

    def matches(self, matchers: tuple[str, ...]) -> bool:
        return any(
            self.path.endswith(matcher)
            if matcher.startswith(".")
            else self.path.startswith(matcher)
            for matcher in matchers
        )

    def line(self) -> str:
        human = self.human
        sizes = f"raw {human(self.raw)}, gzip {human(self.gzip)}, brotli {human(self.brotli)}"
        return f"  {self.path}: {sizes}"

    @staticmethod
    def human(value: int) -> str:
        if value < KIBIBYTE:
            return f"{value} B"
        if value < KIBIBYTE * KIBIBYTE:
            return f"{value / KIBIBYTE:.1f} KiB"
        return f"{value / KIBIBYTE / KIBIBYTE:.2f} MiB"

    @classmethod
    def delta(cls, now: int, then: int) -> str:
        difference = now - then
        sign = "+" if difference >= 0 else ""
        return f"{sign}{cls.human(difference)} ({sign}{difference / then * 100:.1f}%)"
