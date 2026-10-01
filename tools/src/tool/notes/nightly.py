import re
from typing import TYPE_CHECKING, ClassVar
from urllib.parse import quote

from tool.notes.document import Document
from tool.notes.entry import Entry
from tool.notes.line import Line
from tool.notes.release import Release

if TYPE_CHECKING:
    from tool.notes.bump import Bump
    from tool.notes.web import Web


class Nightly:
    """The dated nightly's notes: stable releases cut between the two dates, and merged changes.

    Of rust-lang/rust's merged pull requests it reads those labelled for the release notes, and
    those touching what this repository leans on: rustdoc JSON, which the contract IDs digest
    (a change there rotates them), and the wasm targets.
    """

    NOTES: ClassVar[str] = "https://raw.githubusercontent.com/rust-lang/rust/HEAD/RELEASES.md"
    REPOSITORY: ClassVar[str] = "rust-lang/rust"
    # Each label read, and the part its pull requests go to.
    LABELS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("A-rustdoc-json", "breaking"),
        ("relnotes", "features"),
        ("O-wasm", "features"),
    )
    # A rollup merges others, each of which is listed on its own.
    ROLLUP: ClassVar[str] = "Rollup of"
    DATE: ClassVar[re.Pattern[str]] = re.compile(r"\((\d{4}-\d{2}-\d{2})\)")

    def __init__(self, web: Web) -> None:
        self.web = web

    def entry(self, bump: Bump) -> Entry:
        links = (
            self.NOTES,
            f"https://github.com/{self.REPOSITORY}/pulls?q={quote(self.query(bump))}",
        )
        text = self.web.text(self.NOTES) or ""
        stable = tuple(
            Release.parse(version.text, self.NOTES, body)
            for version, title, body in Document.parse(text).sections
            if (date := self.DATE.search(title)) is not None and bump.old < date[1] <= bump.new
        )
        merged = self.merged(bump)
        releases = (*((merged,) if not merged.empty else ()), *stable)
        return Entry(bump, "rust-lang/rust" if releases else "", links, releases)

    def query(self, bump: Bump) -> str:
        return f"repo:{self.REPOSITORY} is:pr is:merged merged:{bump.old}..{bump.new}"

    def merged(self, bump: Bump) -> Release:
        parts: dict[str, list[Line]] = {"breaking": [], "features": [], "fixes": []}
        seen: set[str] = set()
        for label, part in self.LABELS:
            query = quote(f"{self.query(bump)} label:{label}")
            found = self.web.github(f"search/issues?q={query}&per_page=50&sort=created&order=asc")
            items = found.get("items") if isinstance(found, dict) else None
            for item in items if isinstance(items, list) else ():
                line = self.line(item, label)
                if line is not None and line.link not in seen:
                    seen.add(line.link)
                    parts[part].append(line)
        return Release(
            f"nightly-{bump.new}",
            f"https://github.com/{self.REPOSITORY}/pulls?q={quote(self.query(bump))}",
            tuple(parts["breaking"]),
            tuple(parts["features"]),
            tuple(parts["fixes"]),
        )

    def line(self, item: object, label: str) -> Line | None:
        """Return the line a merged pull request reads as, or `None` for a rollup."""
        if not isinstance(item, dict):
            return None
        url, title = str(item.get("html_url", "")), str(item.get("title", ""))
        line = None if not url or title.startswith(self.ROLLUP) else Line.clean(title)
        return None if line is None else Line(f"{line.text} ({label})", url)
