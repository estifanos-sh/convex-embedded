"""The browser WASM module's bytes by crate family, crate, module and function."""

from collections import Counter
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.size.entry import Entry
from tool.size.strings import Strings
from tool.size.symbol import Symbol

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

    from tool.core.shell import Shell


class Attribution:
    TOP: ClassVar[int] = 40
    MODULES: ClassVar[int] = 60

    def __init__(self, shell: Shell, root: Path) -> None:
        self.shell = shell
        self.root = root
        # Each artifact's symbols, read once: twiggy takes seconds over a names build, and the
        # report, the crate table and the size gate all read the same one.
        self.read_symbols: dict[Path, list[Symbol]] = {}

    def read(self, artifact: Path, shipped: Path) -> dict[str, Any]:
        """Attribute every byte of `artifact`, a names build, and size `shipped` beside it."""
        symbols = self.symbols(artifact)
        functions = [symbol for symbol in symbols if symbol.kind == "function"]
        by = self.by
        standard = [symbol for symbol in functions if symbol.family == "std"]
        return {
            "artifact": {
                "names": Entry.open(artifact.parent, artifact).raw,
                "shipped": self.entry(shipped),
            },
            "kinds": by(symbols, lambda symbol: symbol.kind),
            "data": Strings(self.shell, self.root).read(artifact),
            "families": by(functions, lambda symbol: symbol.family),
            "crates": by(functions, lambda symbol: symbol.crate),
            "modules": by(functions, lambda symbol: symbol.module)[: self.MODULES],
            "standard": by(standard, lambda symbol: symbol.serves or "<std itself>"),
            "functions": [
                {"name": symbol.plain, "size": symbol.size, "crate": symbol.crate}
                for symbol in sorted(functions, key=lambda symbol: -symbol.size)[: self.TOP]
            ],
            "metadata": [
                {"name": symbol.name, "size": symbol.size}
                for symbol in sorted(symbols, key=lambda symbol: -symbol.size)
                if symbol.kind != "function"
            ][:20],
        }

    def symbols(self, artifact: Path) -> list[Symbol]:
        if artifact not in self.read_symbols:
            items = json.loads(self.shell.read("twiggy", "top", "--format", "json", artifact))
            self.read_symbols[artifact] = [
                Symbol(item["name"], item["shallow_size"]) for item in items
            ]
        return self.read_symbols[artifact]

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
