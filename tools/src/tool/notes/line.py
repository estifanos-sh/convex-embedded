from dataclasses import dataclass
import html
import re
from typing import ClassVar, Self


@dataclass(frozen=True, slots=True)
class Line:
    """One change a release names, trimmed to a line, with the link that says more."""

    text: str
    link: str = ""
    # The release that brought it, when an entry gathers several.
    version: str = ""

    WIDTH: ClassVar[int] = 160
    SHORTEST: ClassVar[int] = 3
    LINK: ClassVar[re.Pattern[str]] = re.compile(r"\[([^\]]*)\]\(([^)\s]+)[^)]*\)")
    URL: ClassVar[re.Pattern[str]] = re.compile(r"https?://\S+")
    # GitHub's generated notes end each line with its author and pull request.
    AUTHOR: ClassVar[re.Pattern[str]] = re.compile(r"\s+(?:by|from)\s+@[\w-]+(?:\[bot\])?.*$")
    HASH: ClassVar[re.Pattern[str]] = re.compile(
        r"\s*\(?\[?\b(?=[0-9a-f]*\d)[0-9a-f]{7,40}\b\]?\)?",
    )

    @classmethod
    def clean(cls, raw: str, version: str = "") -> Self | None:
        """Return the line a markdown bullet says, its first link kept apart, or `None`."""
        raw = html.unescape(raw)
        links = [url for _, url in cls.LINK.findall(raw)] + cls.URL.findall(raw)
        text = cls.LINK.sub(lambda found: found[1], raw)
        text = cls.AUTHOR.sub("", text)
        text = cls.URL.sub("", text)
        text = cls.HASH.sub("", text)
        text = re.sub(r"[*_]{2}|<[^>]+>", "", text)
        text = re.sub(r"\s+", " ", text).strip(" -:,;")
        if len(text) < cls.SHORTEST:
            return None
        if len(text) > cls.WIDTH:
            text = text[: cls.WIDTH - 1].rstrip() + "…"
        link = next((url.rstrip(".,)") for url in links if "github.com" in url), "")
        return cls(text, link or next(iter(links), ""), version)

    def encode(self) -> dict[str, str]:
        return {"text": self.text, "link": self.link, "version": self.version}

    @classmethod
    def decode(cls, loaded: object) -> Self | None:
        if not isinstance(loaded, dict) or not isinstance(loaded.get("text"), str):
            return None
        return cls(loaded["text"], str(loaded.get("link", "")), str(loaded.get("version", "")))
