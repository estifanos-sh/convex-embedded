"""The browser WASM module's bytes by crate family, crate, module and function."""

from collections import Counter
import json
from typing import TYPE_CHECKING, Any

from tool.size.breakdown import Breakdown
from tool.size.entry import Entry
from tool.size.strings import Strings
from tool.size.symbol import Symbol

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

    from tool.core.shell import Shell


class Attribution:
    def __init__(self, shell: Shell, root: Path) -> None:
        self.shell = shell
        self.root = root

    def read(self, artifact: Path, shipped: Path) -> dict[str, Any]:
        """Attribute every byte of `artifact`, a names build, and size `shipped` beside it."""
        symbols = self.symbols(artifact)
        functions = tuple(symbol for symbol in symbols if symbol.kind == "function")
        by = self.by
        standard = [symbol for symbol in functions if symbol.family == "std"]
        return {
            "tool": "twiggy",
            "artifact": self.entry(shipped),
            "names": Entry.open(artifact.parent, artifact).raw,
            **Breakdown(functions).read(),
            "kinds": by(symbols, lambda symbol: symbol.kind),
            "data": Strings(self.shell, self.root).read(artifact),
            "families": by(list(functions), lambda symbol: symbol.family),
            "standard": by(standard, lambda symbol: symbol.serves or "<std itself>"),
        }

    def symbols(self, artifact: Path) -> list[Symbol]:
        items = json.loads(self.shell.read("twiggy", "top", "--format", "json", artifact))
        return [Symbol(item["name"], item["shallow_size"]) for item in items]

    @staticmethod
    def entry(file: Path) -> dict[str, int]:
        entry = Entry.open(file.parent, file)
        return {"raw": entry.raw, "gzip": entry.gzip, "brotli": entry.brotli}

    @staticmethod
    def by(symbols: list[Symbol], key: Callable[[Symbol], str]) -> list[dict[str, Any]]:
        sizes: Counter[str] = Counter()
        counts: Counter[str] = Counter()
        for symbol in symbols:
            sizes[key(symbol)] += symbol.size
            counts[key(symbol)] += 1
        return [
            {"name": name, "size": size, "count": counts[name]}
            for name, size in sizes.most_common()
        ]
