"""The package size report: every shipped artifact raw, gzip -9 and brotli q11."""

from dataclasses import asdict
from datetime import UTC, datetime
import json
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
    PROFILES = ("browser-runtime", "install-payload")
    LARGEST = 12
    EVIDENCE_LINES = 10

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def read(self, *, cargo: bool = True) -> dict[str, Any]:
        package = self.workspace.package.resolve()
        entries = self.entries(package)
        by_path = {entry.path: entry for entry in entries}
        manifest = json.loads((package / "package.json").read_text())
        evidence = {}
        if cargo:
            wasm = ("--target", "wasm32-wasip1-threads")
            evidence = {
                "duplicates": self.cargo("tree", "-p", "node", *wasm, "-d"),
                "turso": self.cargo(
                    "tree",
                    "-p",
                    "storage",
                    *wasm,
                    "-i",
                    "turso_core",
                    "-e",
                    "features",
                ),
            }
        browser = self.closure(package, ["dist/browser.mjs"], by_path)
        return {
            "cargo": evidence,
            "entries": [asdict(entry) for entry in entries],
            "generatedAt": datetime.now(UTC)
            .isoformat(timespec="milliseconds")
            .replace("+00:00", "Z"),
            "package": {
                "exports": sorted(manifest.get("exports", {})),
                "files": manifest.get("files", []),
            },
            "profiles": {
                "browser-runtime": asdict(Entry.total(browser, "browser-runtime")),
                "install-payload": asdict(Entry.total(entries, "install-payload")),
            },
            "totals": {
                name: asdict(
                    Entry.total(
                        [entry for entry in entries if not matchers or entry.matches(matchers)],
                        name,
                    ),
                )
                for name, matchers in self.TOTALS.items()
            },
        }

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

    def cargo(self, *args: str) -> str:
        result = self.shell.capture("cargo", *args)
        return (result.stdout if result.returncode == 0 else result.stdout + result.stderr).strip()

    @classmethod
    def render(
        cls,
        value: dict[str, Any],
        previous: dict[str, Any] | None,
        compare: str | None,
    ) -> str:
        def entry(data: dict[str, Any]) -> str:
            return Entry(**data).line()

        lines = [
            f"Embedded size report ({value['generatedAt']}, brotli q11)",
            "",
            "Package surface",
            f"  files: {', '.join(value['package']['files'])}",
            f"  exports: {', '.join(value['package']['exports'])}",
            "",
            "Totals",
            *(entry(value["totals"][name]) for name in cls.TOTALS),
            "",
            "Payload profiles",
            *(entry(value["profiles"][name]) for name in cls.PROFILES),
            "",
            "Largest files",
            *(entry(item) for item in value["entries"][: cls.LARGEST]),
        ]
        if value["cargo"]:
            lines += ["", "Cargo evidence", *cls.evidence(value["cargo"])]
        if previous is not None:
            lines += ["", f"Compared with {compare}", *cls.compared(value, previous)]
        return "\n".join(lines)

    @classmethod
    def evidence(cls, cargo: dict[str, str]) -> list[str]:
        lines = []
        for name, output in cargo.items():
            listed = output.splitlines()
            more = len(listed) - cls.EVIDENCE_LINES
            shown = "\n".join(listed[: cls.EVIDENCE_LINES]) + (
                f"\n... {more} more lines" if more > 0 else ""
            )
            lines.append(f"  {name}: {shown.replace(chr(10), chr(10) + '    ')}")
        return lines

    @classmethod
    def compared(cls, value: dict[str, Any], previous: dict[str, Any]) -> list[str]:
        lines = []
        for name in cls.TOTALS:
            now, then = value["totals"].get(name), previous["totals"].get(name)
            if now and then:
                deltas = ", ".join(
                    f"{kind} {Entry.delta(now[kind], then[kind])}"
                    for kind in ("raw", "gzip", "brotli")
                )
                lines.append(f"  {name}: {deltas}")
        return lines
