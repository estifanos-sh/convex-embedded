"""One artifact's code by crate, module and function, and its generic bodies copied many times."""

from collections import Counter, defaultdict
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar

if TYPE_CHECKING:
    from collections.abc import Callable

    from tool.size.symbol import Symbol


@dataclass(frozen=True, slots=True)
class Breakdown:
    functions: tuple[Symbol, ...]

    # Every function at least this large is listed, so a report's function list is complete above
    # it and a mover compared across two reports is never a cut-off artifact.
    LISTED: ClassVar[int] = 256
    MONOMORPHS: ClassVar[int] = 100

    def read(self) -> dict[str, Any]:
        functions = self.functions
        return {
            "total": sum(symbol.size for symbol in functions),
            "count": len(functions),
            "listed": self.LISTED,
            "crates": self.by(lambda symbol: symbol.crate),
            "modules": [
                {**row, "crate": self.crates[row["name"]]}
                for row in self.by(lambda symbol: symbol.module)
            ],
            "functions": [
                {
                    "name": symbol.plain,
                    "crate": symbol.crate,
                    "module": symbol.module,
                    "size": symbol.size,
                }
                for symbol in sorted(functions, key=lambda symbol: (-symbol.size, symbol.plain))
                if symbol.size >= self.LISTED
            ],
            "monomorphs": self.monomorphs(),
        }

    @property
    def crates(self) -> dict[str, str]:
        """Return the crate each module belongs to."""
        return {symbol.module: symbol.crate for symbol in self.functions}

    def by(self, key: Callable[[Symbol], str]) -> list[dict[str, Any]]:
        sizes: Counter[str] = Counter()
        counts: Counter[str] = Counter()
        for symbol in self.functions:
            sizes[key(symbol)] += symbol.size
            counts[key(symbol)] += 1
        return [
            {"name": name, "size": size, "count": counts[name]}
            for name, size in sorted(sizes.items(), key=lambda item: (-item[1], item[0]))
        ]

    def monomorphs(self) -> list[dict[str, Any]]:
        """Return each generic body compiled more than once, by the bytes its copies take."""
        copies: defaultdict[str, list[Symbol]] = defaultdict(list)
        for symbol in self.functions:
            copies[symbol.generic].append(symbol)
        shared = sorted(
            ((name, symbols) for name, symbols in copies.items() if len(symbols) > 1),
            key=lambda item: (-sum(symbol.size for symbol in item[1]), item[0]),
        )
        return [
            {
                "name": name,
                "crate": symbols[0].crate,
                "count": len(symbols),
                "size": sum(symbol.size for symbol in symbols),
                "largest": max(symbol.size for symbol in symbols),
            }
            for name, symbols in shared[: self.MONOMORPHS]
        ]
