from typing import TYPE_CHECKING, ClassVar

from tool.notes.archive import Archive
from tool.notes.document import Document
from tool.notes.entry import Entry
from tool.notes.github import GitHub
from tool.notes.version import Version

if TYPE_CHECKING:
    from pathlib import Path

    from tool.notes.bump import Bump
    from tool.notes.web import Web


class Crate:
    """A crate's notes: the `CHANGELOG.md` its registry source ships, else its GitHub releases.

    The source is read where cargo unpacked it (`$CARGO_HOME/registry/src`), else downloaded.
    """

    API: ClassVar[str] = "https://crates.io/api/v1/crates/"
    STATIC: ClassVar[str] = "https://static.crates.io/crates/"
    NAMES: ClassVar[tuple[str, ...]] = (
        "CHANGELOG.md",
        "Changelog.md",
        "changelog.md",
        "CHANGES.md",
        "RELEASES.md",
        "RELEASE-NOTES.md",
    )

    def __init__(self, web: Web, cargo: Path) -> None:
        self.web = web
        self.cargo = cargo
        self.github = GitHub(web)

    def entry(self, bump: Bump) -> Entry:
        old, new = Version.decode(bump.old), Version.decode(bump.new)
        found = self.web.json(f"{self.API}{bump.name}")
        meta = found.get("crate") if isinstance(found, dict) else None
        slug = GitHub.slug(meta.get("repository")) if isinstance(meta, dict) else None
        links = (
            f"https://crates.io/crates/{bump.name}/{bump.new}",
            *((f"https://github.com/{slug}",) if slug else ()),
        )
        if old is None or new is None:
            return Entry(bump, "", links)
        text = self.changelog(bump)
        if text is not None:
            releases = Document.parse(text).releases(old, new, links[-1])
            if releases:
                return Entry(bump, "CHANGELOG.md", links, releases)
        if slug is None:
            return Entry(bump, "", links)
        releases = self.github.releases(slug, bump.name, old, new)
        return Entry(bump, "GitHub releases" if releases else "", links, releases)

    def changelog(self, bump: Bump) -> str | None:
        folder = f"{bump.name}-{bump.new}"
        for source in sorted((self.cargo / "registry/src").glob(f"*/{folder}")):
            for name in self.NAMES:
                if (source / name).is_file():
                    return (source / name).read_text(errors="replace")
        data = self.web.fetch(f"{self.STATIC}{bump.name}/{folder}.crate")
        return None if data is None else Archive(data).changelog()
