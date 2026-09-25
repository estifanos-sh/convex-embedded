"""The WASM data section's text, attributed to the crate whose string literals it matches."""

from collections import Counter
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, Any, ClassVar

from tool.wasm import Wasm

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Strings:
    DATA_SECTION: ClassVar[int] = 11
    # A window this long names one literal: shorter ones match many crates' text.
    WINDOW: ClassVar[int] = 8
    RUN: ClassVar[re.Pattern[bytes]] = re.compile(rb"[\x20-\x7e\n\t]{6,}")
    LITERAL: ClassVar[re.Pattern[str]] = re.compile(r'"((?:[^"\\\n]|\\.|\\\n)*)"|r#*"([^"]*)"')
    PLACEHOLDER: ClassVar[re.Pattern[str]] = re.compile(r"\{[^{}]*\}")
    SKIPPED: ClassVar[tuple[str, ...]] = ("/target", "/tests", "/benches", "/examples")

    def __init__(self, shell: Shell, root: Path) -> None:
        self.shell = shell
        self.root = root

    def read(self, artifact: Path) -> dict[str, Any]:
        data = self.section(artifact.read_bytes())
        runs = self.RUN.findall(data)
        text = sum(len(run) for run in runs)
        owners = self.attribute(runs, self.index())
        return {
            "bytes": len(data),
            "text": text,
            "zero": data.count(0),
            "binary": len(data) - text - data.count(0),
            "crates": [{"name": name, "size": size} for name, size in owners.most_common()],
        }

    def section(self, module: bytes) -> bytes:
        reader = Wasm(module)
        while reader.offset < len(module):
            section = reader.byte()
            size = reader.unsigned()
            if section == self.DATA_SECTION:
                return module[reader.offset : reader.offset + size]
            reader.offset += size
        return b""

    def sources(self) -> list[tuple[str, Path]]:
        """Return every crate the browser artifact links, ours first, then std, by source root."""
        metadata = json.loads(
            self.shell.read(
                "cargo",
                "metadata",
                "--format-version",
                "1",
                "--filter-platform",
                "wasm32-wasip1-threads",
            ),
        )
        packages = {package["id"]: package for package in metadata["packages"]}
        nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
        [root] = [key for key, package in packages.items() if package["name"] == "node"]
        seen: set[str] = set()
        pending = [root]
        while pending:
            key = pending.pop()
            if key in seen:
                continue
            seen.add(key)
            pending += [
                dependency["pkg"]
                for dependency in nodes[key]["deps"]
                if any(kind["kind"] is None for kind in dependency["dep_kinds"])
            ]
        linked = sorted(
            (packages[key]["name"], Path(packages[key]["manifest_path"]).parent) for key in seen
        )
        sysroot = self.shell.read("rustc", "--print", "sysroot").strip()
        ours = [item for item in linked if item[1].is_relative_to(self.root)]
        rest = [item for item in linked if not item[1].is_relative_to(self.root)]
        return [*ours, ("std", Path(sysroot) / "lib/rustlib/src/rust/library"), *rest]

    def index(self) -> dict[str, str]:
        """Map every window of every crate's string literals to the first crate that holds it."""
        index: dict[str, str] = {}
        window = self.WINDOW
        for name, directory in self.sources():
            owner = "turso" if name.startswith("turso") else name
            for file in directory.rglob("*.rs"):
                if any(part in file.as_posix() for part in self.SKIPPED):
                    continue
                for match in self.LITERAL.finditer(file.read_text(errors="ignore")):
                    literal = self.unescape(match.group(1) or match.group(2) or "")
                    for part in self.PLACEHOLDER.split(literal):
                        for start in range(len(part) - window + 1):
                            index.setdefault(part[start : start + window], owner)
        return index

    @staticmethod
    def unescape(literal: str) -> str:
        literal = re.sub(r"\\\n\s*", "", literal)
        for escaped, plain in (("\\n", "\n"), ('\\"', '"'), ("\\t", "\t"), ("\\\\", "\\")):
            literal = literal.replace(escaped, plain)
        return literal.replace("{{", "{").replace("}}", "}")

    @classmethod
    def attribute(cls, runs: list[bytes], index: dict[str, str]) -> Counter[str]:
        """Give each byte of each text run to the crate whose literal window starts there.

        A run's last bytes, too short for a window, go to the crate that matched just before them.
        """
        owners: Counter[str] = Counter()
        window = cls.WINDOW
        for run in runs:
            text = run.decode("latin-1")
            last = None
            for start in range(len(text)):
                piece = text[start : start + window]
                owner = index.get(piece) if len(piece) == window else last
                owners[owner or "<unmatched>"] += 1
                last = owner if len(piece) == window else last
        return owners
