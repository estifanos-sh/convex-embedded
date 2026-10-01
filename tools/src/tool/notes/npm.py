from typing import TYPE_CHECKING, ClassVar
from urllib.parse import quote

from tool.notes.archive import Archive
from tool.notes.document import Document
from tool.notes.entry import Entry
from tool.notes.github import GitHub
from tool.notes.version import Version

if TYPE_CHECKING:
    from tool.notes.bump import Bump
    from tool.notes.web import Web


class Npm:
    """An npm package's notes: its repository's GitHub releases, else its tarball's changelog."""

    REGISTRY: ClassVar[str] = "https://registry.npmjs.org/"

    def __init__(self, web: Web) -> None:
        self.web = web
        self.github = GitHub(web)

    def entry(self, bump: Bump) -> Entry:
        old, new = Version.decode(bump.old), Version.decode(bump.new)
        found = self.web.json(f"{self.REGISTRY}{quote(bump.name, safe='@')}/{bump.new}")
        meta = found if isinstance(found, dict) else {}
        slug = GitHub.slug(meta.get("repository"))
        links = (
            f"https://www.npmjs.com/package/{bump.name}/v/{bump.new}",
            *((f"https://github.com/{slug}",) if slug else ()),
        )
        if old is None or new is None:
            return Entry(bump, "", links)
        if slug is not None:
            releases = self.github.releases(slug, bump.name, old, new)
            if releases:
                return Entry(bump, "GitHub releases", links, releases)
        dist = meta.get("dist")
        tarball = dist.get("tarball") if isinstance(dist, dict) else None
        data = self.web.fetch(tarball) if isinstance(tarball, str) else None
        text = None if data is None else Archive(data).changelog()
        if text is None:
            return Entry(bump, "", links)
        releases = Document.parse(text).releases(old, new, links[-1])
        return Entry(bump, "CHANGELOG.md" if releases else "", links, releases)
