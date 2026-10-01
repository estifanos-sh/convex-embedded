"""The package size report: every shipped artifact raw, gzip -9 and brotli q11."""

from dataclasses import asdict
import re
from types import MappingProxyType
from typing import TYPE_CHECKING, Any

from tool.size.entry import Entry

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Sizes:
    ARTIFACT = re.compile(r"\.(?:wasm|node|mjs|js|d\.mts)$")
    UNSHIPPED = frozenset(
        {"dist/node.mjs", "dist/node.d.mts", "dist/native.mjs", "dist/native.d.mts"},
    )
    TOTALS = MappingProxyType(
        {
            "dist": (),
            "wasm": ("dist/wasm/",),
            "native": ("dist/native/",),
            "js": (".mjs", ".js"),
            "types": (".d.mts",),
        },
    )
    DEPENDENCY = re.compile(
        r"""(?:\b(?:import|export)\s+(?:[^'"]*?\s+from\s+)?|import\(\s*|new URL\(\s*)"""
        r"""["'](\./[^"']+)["']""",
    )

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def payload(self) -> dict[str, Any]:
        """Return the bytes the package ships, raw, gzip and brotli, by kind and by profile.

        `browser-runtime` is what the browser entry reaches; `install-payload` every shipped file.
        """
        package = self.workspace.package.resolve()
        entries = self.entries(package)
        by_path = {entry.path: entry for entry in entries}
        browser = self.closure(package, ["dist/browser.mjs"], by_path)
        totals = {
            name: Entry.total(
                [entry for entry in entries if not matchers or entry.matches(matchers)],
                name,
            )
            for name, matchers in self.TOTALS.items()
        }
        profiles = {
            "browser-runtime": Entry.total(browser, "browser-runtime"),
            "install-payload": Entry.total(entries, "install-payload"),
        }
        return {name: asdict(entry) for name, entry in (totals | profiles).items()}

    def entries(self, package: Path) -> list[Entry]:
        dist = package / "dist"
        files = sorted(dist.rglob("*")) if dist.exists() else []
        return sorted(
            (
                Entry.open(package, file)
                for file in files
                if file.is_file()
                and self.ARTIFACT.search(file.name)
                and not file.relative_to(package).as_posix().startswith("dist/native/")
                and file.relative_to(package).as_posix() not in self.UNSHIPPED
            ),
            key=lambda entry: (-entry.raw, entry.path),
        )

    def closure(self, package: Path, seeds: list[str], entries: dict[str, Entry]) -> list[Entry]:
        """Return the shipped modules a runtime entry reaches through relative imports."""
        seen: set[str] = set()
        pending = list(seeds)
        while pending:
            path = pending.pop()
            if path in seen:
                continue
            seen.add(path)
            file = package / path
            if not path.endswith((".mjs", ".js")) or not file.exists():
                continue
            for match in self.DEPENDENCY.finditer(file.read_text()):
                specifier = re.split(r"[?#]", match.group(1), maxsplit=1)[0]
                dependency = (file.parent / specifier).resolve().relative_to(package).as_posix()
                if dependency in entries and dependency not in seen:
                    pending.append(dependency)
        return [entries[path] for path in seen if path in entries]
