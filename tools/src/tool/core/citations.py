from dataclasses import dataclass
from pathlib import PurePosixPath
import re
from typing import TYPE_CHECKING, ClassVar, Self

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True)
class Citations:
    """What the documentation cites from the tree, each of which must exist as cited.

    A link names a tracked file or directory, relative to its page, or a docs page by its site
    slug (`/features/guarantees`). A code block after a `<!-- sample: path -->` line appears
    verbatim in that file, so a guide's samples are code a checked file holds.
    """

    # Every tracked file's text, by its path from the checkout root.
    files: dict[str, str]

    SITE: ClassVar[str] = "docs/content/"
    PAGES: ClassVar[tuple[str, ...]] = ("docs/content/", "packages/embedded/README.md")
    LINK: ClassVar[re.Pattern[str]] = re.compile(
        r"\]\((?!https?:|mailto:|#)([^)#\s]+)(?:#[^)]*)?\)",
    )
    SAMPLE: ClassVar[re.Pattern[str]] = re.compile(
        r"<!-- sample: (?P<path>\S+) -->\s*```[a-z]*\n(?P<code>.*?)```",
        re.DOTALL,
    )

    @classmethod
    def open(cls, shell: Shell, root: Path) -> Self:
        tracked = shell.read("jj", "file", "list").splitlines()
        return cls(
            {
                path: (root / path).read_text(errors="replace")
                for path in tracked
                if path.endswith((".md", ".rs", ".ts", ".tsx", ".json", ".html"))
            },
        )

    def check(self) -> list[str]:
        """Return every link or sample whose file does not exist as cited, one line each."""
        return [
            f"{page}: {finding}"
            for page in sorted(self.files)
            if page.startswith(self.PAGES) and page.endswith(".md")
            for finding in (*self.links(page), *self.samples(page))
        ]

    def links(self, page: str) -> Iterator[str]:
        base = PurePosixPath(page).parent
        for target in self.LINK.findall(self.files[page]):
            path = (
                f"{self.SITE}{target.strip('/')}/+page.md"
                if target.startswith("/")
                else self.normal(base / target)
            )
            if path not in self.files and not any(
                file.startswith(f"{path}/") for file in self.files
            ):
                yield f"link `{target}` names no tracked file or directory"

    def normal(self, path: PurePosixPath) -> str:
        """`path` with each `..` taken back, as a path from the checkout root."""
        parts: list[str] = []
        for part in path.parts:
            if part == "..":
                parts = parts[:-1]
            elif part != ".":
                parts.append(part)
        return "/".join(parts)

    def samples(self, page: str) -> Iterator[str]:
        for sample in self.SAMPLE.finditer(self.files[page]):
            path = sample["path"]
            if sample["code"] not in self.files.get(path, ""):
                yield f"a sample is not verbatim in `{path}`"
