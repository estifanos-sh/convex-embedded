from concurrent.futures import ThreadPoolExecutor
import json
import tarfile
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import ToolError
from tool.notes.entry import Entry

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path

    from tool.notes.bump import Bump
    from tool.notes.kind import Kind
    from tool.notes.source import Source


class Collector:
    """Reads every moved dependency's notes at once, a bounded pool of them in flight.

    An entry whose notes were found is cached under `folder` by kind, name and both versions,
    which fix what it says, so a rerun of the same update reads nothing. One that found none is
    asked again next time: the notes may be published by then, or the network back.
    """

    WORKERS: ClassVar[int] = 8

    def __init__(self, folder: Path, sources: Mapping[Kind, Source]) -> None:
        self.folder = folder
        self.sources = sources

    def collect(self, bumps: tuple[Bump, ...]) -> tuple[Entry, ...]:
        with ThreadPoolExecutor(self.WORKERS) as pool:
            entries = list(pool.map(self.entry, bumps))
        return tuple(sorted(entries, key=lambda entry: entry.bump.sort))

    def entry(self, bump: Bump) -> Entry:
        path = self.folder / bump.key
        try:
            cached = Entry.decode(json.loads(path.read_text()))
        except OSError, ValueError:
            cached = None
        if cached is not None and cached.bump == bump:
            return cached
        source = self.sources.get(bump.kind)
        if source is None:
            return Entry(bump)
        try:
            entry = source.entry(bump)
        except ToolError, OSError, ValueError, KeyError, TypeError, tarfile.TarError:
            return Entry(bump)
        if entry.source:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(entry.encode(), indent=2) + "\n")
        return entry
