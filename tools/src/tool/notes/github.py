import re
from typing import TYPE_CHECKING, Any, ClassVar

from tool.notes.release import Release
from tool.notes.version import Version

if TYPE_CHECKING:
    from tool.notes.web import Web


class GitHub:
    """A repository's GitHub releases between two versions, newest first."""

    # Pages of a hundred releases read before giving up on reaching the old version.
    PAGES: ClassVar[int] = 3
    SLUG: ClassVar[re.Pattern[str]] = re.compile(
        r"github\.com[:/]+([\w.-]+)/([\w.-]+?)(?:\.git)?(?:[/#?].*)?$",
    )
    SHORT: ClassVar[re.Pattern[str]] = re.compile(r"^(?:github:)?([\w.-]+)/([\w.-]+)$")

    # Tag prefixes that name no package (`version_132`, `release-1.2.0`).
    GENERIC: ClassVar[frozenset[str]] = frozenset({"version", "release", "rel"})

    def __init__(self, web: Web) -> None:
        self.web = web

    @classmethod
    def slug(cls, url: object) -> str | None:
        """Return `owner/repo` for a repository URL or npm shorthand on GitHub, or `None`."""
        if isinstance(url, dict):
            url = url.get("url")
        if not isinstance(url, str):
            return None
        found = cls.SHORT.match(url.strip()) or cls.SLUG.search(url.strip())
        return None if found is None else f"{found[1]}/{found[2]}"

    @staticmethod
    def owns(tag: str, name: str) -> bool:
        """Whether `tag` is a release of `name`: bare (`v1.2.3`), or prefixed by its name."""
        version = Version.PATTERN.search(tag)
        prefix = tag[: version.start()] if version else tag
        prefix = prefix.rstrip("@-_/v").casefold()
        if not prefix or prefix in GitHub.GENERIC:
            return True
        short = name.rsplit("/", 1)[-1].casefold()
        return prefix in {name.casefold(), short} or prefix.endswith(f"/{short}")

    def releases(self, slug: str, name: str, old: Version, new: Version) -> tuple[Release, ...]:
        found: list[tuple[Version, Release]] = []
        for page in range(1, self.PAGES + 1):
            listed = self.web.github(f"repos/{slug}/releases?per_page=100&page={page}")
            if not isinstance(listed, list) or not listed:
                break
            seen = [item for item in listed if isinstance(item, dict) and self.mine(item, name)]
            for item in seen:
                version = Version.find(str(item["tag_name"]))
                if version is not None and version.within(old, new):
                    found.append((version, self.release(version, item)))
            versions = [Version.find(str(item["tag_name"])) for item in seen]
            if any(version is not None and version <= old for version in versions):
                break
        found.sort(key=lambda pair: pair[0], reverse=True)
        return tuple(release for _, release in found)

    def mine(self, item: dict[str, Any], name: str) -> bool:
        tag = item.get("tag_name")
        return isinstance(tag, str) and not item.get("draft") and self.owns(tag, name)

    @staticmethod
    def release(version: Version, item: dict[str, Any]) -> Release:
        return Release.parse(
            version.text,
            str(item.get("html_url", "")),
            str(item.get("body") or ""),
        )
