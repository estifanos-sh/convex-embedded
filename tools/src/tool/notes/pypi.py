from typing import TYPE_CHECKING, ClassVar

from tool.notes.entry import Entry
from tool.notes.github import GitHub
from tool.notes.version import Version

if TYPE_CHECKING:
    from tool.notes.bump import Bump
    from tool.notes.web import Web


class Pypi:
    """A PyPI project's notes: the GitHub releases of the repository its project URLs name."""

    API: ClassVar[str] = "https://pypi.org/pypi/"

    def __init__(self, web: Web) -> None:
        self.web = web
        self.github = GitHub(web)

    def entry(self, bump: Bump) -> Entry:
        old, new = Version.decode(bump.old), Version.decode(bump.new)
        found = self.web.json(f"{self.API}{bump.name}/json")
        info = found.get("info") if isinstance(found, dict) else None
        info = info if isinstance(info, dict) else {}
        urls = info.get("project_urls")
        named = [*(urls.values() if isinstance(urls, dict) else ()), info.get("home_page")]
        slug = next((slug for url in named if (slug := GitHub.slug(url)) is not None), None)
        links = (
            f"https://pypi.org/project/{bump.name}/{bump.new}/",
            *((f"https://github.com/{slug}",) if slug else ()),
        )
        if old is None or new is None or slug is None:
            return Entry(bump, "", links)
        releases = self.github.releases(slug, bump.name, old, new)
        return Entry(bump, "GitHub releases" if releases else "", links, releases)
