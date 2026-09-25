from collections import Counter
from dataclasses import dataclass, field
import json
from typing import TYPE_CHECKING, Any, ClassVar

if TYPE_CHECKING:
    from pathlib import Path

    from tool.size.symbol import Symbol


@dataclass(frozen=True, slots=True)
class Baseline:
    """The browser module's code by crate, and every function over `LARGE`, as last accepted.

    A crate that grows past its bytes by more than `TOLERANCE`, a large function that does, and a
    function newly over `LARGE` each fail the gate; anything that shrank lowers the baseline, so
    the numbers only ratchet down.
    """

    crates: dict[str, int] = field(default_factory=dict)
    functions: dict[str, int] = field(default_factory=dict)

    LARGE: ClassVar[int] = 16 * 1024
    TOLERANCE: ClassVar[float] = 0.02

    @classmethod
    def open(cls, path: Path) -> Baseline:
        if not path.exists():
            return cls()
        data = json.loads(path.read_text())
        return cls(crates=data["crates"], functions=data["functions"])

    @classmethod
    def measure(cls, symbols: list[Symbol]) -> Baseline:
        crates: Counter[str] = Counter()
        functions: Counter[str] = Counter()
        for symbol in symbols:
            if symbol.kind != "function":
                continue
            crates[symbol.crate] += symbol.size
            functions[symbol.plain] += symbol.size
        large = {name: size for name, size in functions.items() if size > cls.LARGE}
        return cls(crates=dict(crates), functions=large)

    def problems(self, now: Baseline) -> list[str]:
        """Return what `now` grew past this baseline, one line each."""
        found = []
        for crate, size in sorted(now.crates.items()):
            limit = self.crates.get(crate, 0) * (1 + self.TOLERANCE)
            if size > limit:
                found.append(f"crate {crate}: {size} bytes, over {int(limit)}")
        for name, size in sorted(now.functions.items()):
            base = self.functions.get(name)
            if base is None:
                found.append(f"function over {self.LARGE} bytes: {name} ({size} bytes)")
            elif size > base * (1 + self.TOLERANCE):
                found.append(
                    f"function {name}: {size} bytes, over {int(base * (1 + self.TOLERANCE))}",
                )
        return found

    def ratchet(self, now: Baseline) -> Baseline:
        """Return this baseline lowered to whatever `now` shrank."""
        return Baseline(
            crates={
                name: min(size, now.crates[name])
                for name, size in self.crates.items()
                if name in now.crates
            },
            functions={
                name: min(size, now.functions[name])
                for name, size in self.functions.items()
                if name in now.functions
            },
        )

    def write(self, path: Path) -> None:
        data: dict[str, Any] = {
            "large": self.LARGE,
            "tolerance": self.TOLERANCE,
            "crates": dict(sorted(self.crates.items(), key=lambda item: -item[1])),
            "functions": dict(sorted(self.functions.items(), key=lambda item: -item[1])),
        }
        path.write_text(json.dumps(data, indent=2) + "\n")
