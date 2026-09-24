"""The package size report: every shipped artifact raw, gzip -9 and brotli q11."""

import gzip
import json
import re
import subprocess
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import brotli

from tool.core.shell import Shell
from tool.core.workspace import Workspace

ARTIFACT = re.compile(r"\.(?:wasm|node|mjs|js|d\.mts)$")
UNSHIPPED = {"dist/node.mjs", "dist/node.d.mts", "dist/native.mjs", "dist/native.d.mts"}
TOTALS = {
    "dist": (),
    "wasm": ("dist/wasm/",),
    "native": ("dist/native/",),
    "js": (".mjs", ".js"),
    "types": (".d.mts",),
}
DEPENDENCY = re.compile(
    r"""(?:\b(?:import|export)\s+(?:[^'"]*?\s+from\s+)?|import\(\s*|new URL\(\s*)["'](\./[^"']+)["']"""
)


@dataclass(frozen=True)
class Entry:
    brotli: int
    gzip: int
    path: str
    raw: int

    @staticmethod
    def of(package: Path, file: Path) -> Entry:
        data = file.read_bytes()
        return Entry(
            brotli=len(brotli.compress(data, quality=11)),
            gzip=len(gzip.compress(data, compresslevel=9, mtime=0)),
            path=file.relative_to(package).as_posix(),
            raw=len(data),
        )

    @staticmethod
    def total(entries: list[Entry], name: str) -> Entry:
        unique = {entry.path: entry for entry in entries}.values()
        return Entry(
            sum(entry.brotli for entry in unique),
            sum(entry.gzip for entry in unique),
            name,
            sum(entry.raw for entry in unique),
        )

    def line(self) -> str:
        return f"  {self.path}: raw {_bytes(self.raw)}, gzip {_bytes(self.gzip)}, brotli {_bytes(self.brotli)}"


def _bytes(value: int) -> str:
    if value < 1024:
        return f"{value} B"
    if value < 1024 * 1024:
        return f"{value / 1024:.1f} KiB"
    return f"{value / 1024 / 1024:.2f} MiB"


def _matches(entry: Entry, matchers: tuple[str, ...]) -> bool:
    return any(
        entry.path.endswith(matcher) if matcher.startswith(".") else entry.path.startswith(matcher)
        for matcher in matchers
    )


def _closure(package: Path, seeds: list[str], entries: dict[str, Entry]) -> list[Entry]:
    """The shipped modules a runtime entry reaches through relative imports."""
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
        for match in DEPENDENCY.finditer(file.read_text()):
            specifier = re.split(r"[?#]", match.group(1), maxsplit=1)[0]
            dependency = (file.parent / specifier).resolve().relative_to(package).as_posix()
            if dependency in entries and dependency not in seen:
                pending.append(dependency)
    return [entries[path] for path in seen if path in entries]


def report(workspace: Workspace, shell: Shell, cargo: bool = True) -> dict[str, Any]:
    package = workspace.package.resolve()
    dist = package / "dist"
    files = sorted(dist.rglob("*")) if dist.exists() else []
    entries = sorted(
        (
            Entry.of(package, file)
            for file in files
            if file.is_file()
            and ARTIFACT.search(file.name)
            and not file.relative_to(package).as_posix().startswith("dist/native/")
            and file.relative_to(package).as_posix() not in UNSHIPPED
        ),
        key=lambda entry: (-entry.raw, entry.path),
    )
    by_path = {entry.path: entry for entry in entries}
    manifest = json.loads((package / "package.json").read_text())
    evidence = {}
    if cargo:
        wasm = ("--target", "wasm32-wasip1-threads")
        evidence = {
            "duplicates": _cargo(shell, "tree", "-p", "node", *wasm, "-d"),
            "turso": _cargo(
                shell, "tree", "-p", "storage", *wasm, "-i", "turso_core", "-e", "features"
            ),
        }
    return {
        "cargo": evidence,
        "entries": [asdict(entry) for entry in entries],
        "generatedAt": datetime.now(UTC).isoformat(timespec="milliseconds").replace("+00:00", "Z"),
        "package": {
            "exports": sorted(manifest.get("exports", {})),
            "files": manifest.get("files", []),
        },
        "profiles": {
            "browser-runtime": asdict(
                Entry.total(_closure(package, ["dist/browser.mjs"], by_path), "browser-runtime")
            ),
            "install-payload": asdict(Entry.total(entries, "install-payload")),
        },
        "totals": {
            name: asdict(
                Entry.total(
                    entries if not matchers else [e for e in entries if _matches(e, matchers)], name
                )
            )
            for name, matchers in TOTALS.items()
        },
    }


def _cargo(shell: Shell, *args: str) -> str:
    result = subprocess.run(
        ["cargo", *args], cwd=shell.cwd, capture_output=True, text=True, check=False
    )
    return (result.stdout if result.returncode == 0 else result.stdout + result.stderr).strip()


def render(value: dict[str, Any], previous: dict[str, Any] | None, compare: str | None) -> str:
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
        *(entry(value["totals"][name]) for name in TOTALS),
        "",
        "Payload profiles",
        *(entry(value["profiles"][name]) for name in ("browser-runtime", "install-payload")),
        "",
        "Largest files",
        *(entry(item) for item in value["entries"][:12]),
    ]
    if value["cargo"]:
        lines += ["", "Cargo evidence"]
        for name, output in value["cargo"].items():
            listed = output.splitlines()
            shown = "\n".join(listed[:10]) + (
                f"\n... {len(listed) - 10} more lines" if len(listed) > 10 else ""
            )
            lines.append(f"  {name}: {shown.replace(chr(10), chr(10) + '    ')}")
    if previous is not None:
        lines += ["", f"Compared with {compare}"]
        for name in TOTALS:
            now, then = value["totals"].get(name), previous["totals"].get(name)
            if now and then:
                deltas = ", ".join(
                    f"{kind} {_delta(now[kind], then[kind])}" for kind in ("raw", "gzip", "brotli")
                )
                lines.append(f"  {name}: {deltas}")
    return "\n".join(lines)


def _delta(now: int, then: int) -> str:
    difference = now - then
    sign = "+" if difference >= 0 else ""
    return f"{sign}{_bytes(difference)} ({sign}{difference / then * 100:.1f}%)"
