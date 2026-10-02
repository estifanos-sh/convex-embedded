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
    verbatim in that file, so a guide's samples are code a checked file holds. A test citation is
    a backticked source path, optionally `path::test_fn`, or a TypeScript test path followed by
    its quoted test names. A path's tail (`disposition.rs`, `durability/power.rs`) names the full
    path cited before it on the page that ends so, and a lone `::test_fn` continues the last path
    cited. `...` or `…` in a quoted name stands for any text, so a long title may be cited by its
    parts.
    """

    # Every tracked file's text, by its path from the checkout root.
    files: dict[str, str]

    SITE: ClassVar[str] = "docs/content/"
    PAGES: ClassVar[tuple[str, ...]] = ("docs/content/", "packages/embedded/README.md")
    # A cited path is read from the checkout root, then from the package, whose tests and sources
    # the pages name without their `packages/embedded/` prefix.
    ROOTS: ClassVar[tuple[str, ...]] = ("", "packages/embedded/", "packages/embedded/src/")
    CITED: ClassVar[re.Pattern[str]] = re.compile(
        r"`(?P<path>[\w./-]*\.(?:rs|ts|tsx))?(?:::(?P<function>\w+))?`"
        r'(?P<names>(?:\s*(?:,|;|and)?\s*"[^"]+")*)',
    )
    LINK: ClassVar[re.Pattern[str]] = re.compile(
        r"\]\((?!https?:|mailto:|#)([^)#\s]+)(?:#[^)]*)?\)",
    )
    SAMPLE: ClassVar[re.Pattern[str]] = re.compile(
        r"<!-- sample: (?P<path>\S+) -->\s*```[a-z]*\n(?P<code>.*?)```",
        re.DOTALL,
    )
    QUOTED: ClassVar[re.Pattern[str]] = re.compile(r'"([^"]+)"')
    ELLIPSIS: ClassVar[re.Pattern[str]] = re.compile(r"\s*(?:\.\.\.|…)\s*")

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
        """Return every citation whose file or test does not exist, one line each."""
        return [
            f"{page}: {finding}"
            for page in sorted(self.files)
            if page.startswith(self.PAGES) and page.endswith(".md")
            for finding in (*self.links(page), *self.samples(page), *self.missing(page))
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

    def missing(self, page: str) -> Iterator[str]:
        text = " ".join(self.files[page].split())
        cited_before: list[str] = []
        current: str | None = None
        for cited in self.CITED.finditer(text):
            path, function, names = cited["path"], cited["function"], cited["names"]
            if path is None and function is None:
                continue
            if path is not None:
                found = self.resolve(path, cited_before)
                if found is None:
                    if self.test(path) or function is not None or names:
                        yield f"`{path}` names no tracked file"
                    continue
                current = found
                cited_before.append(found)
            if current is None:
                yield f"`::{function}` follows no cited file"
                continue
            source = self.files[current]
            if function is not None and not re.search(rf"\bfn {function}\b", source):
                yield f"`{current}::{function}` names no test function there"
            flat = " ".join(source.split())
            for name in self.QUOTED.findall(names or ""):
                if not self.holds(flat, name):
                    yield f'`{current}` has no test "{name}"'

    def resolve(self, path: str, cited_before: list[str]) -> str | None:
        found = next((root + path for root in self.ROOTS if root + path in self.files), None)
        if found is not None:
            return found
        return next((full for full in reversed(cited_before) if full.endswith(f"/{path}")), None)

    def test(self, path: str) -> bool:
        """Whether `path` names a test: an application's own paths in a guide are not citations."""
        return path.startswith(("tests/", "crates/")) or "/tests/" in path

    def holds(self, source: str, name: str) -> bool:
        """Whether `source` holds `name`'s parts in order."""
        at = 0
        for part in self.ELLIPSIS.split(" ".join(name.split())):
            if not part:
                continue
            at = source.find(part, at)
            if at < 0:
                return False
            at += len(part)
        return True
