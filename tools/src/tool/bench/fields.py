from dataclasses import dataclass
from typing import ClassVar

from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Fields:
    """The v2 field held to model A's deployment record for record, ported twice, line by line.

    The ports are `crates/sequence/examples/kinds v2` and `bench/walker.ts kinds v2`. Each runs a
    kinds history with the v2 field beside the deployment, expiring and collecting every eighth
    push, and prints a line per placement (its ops, root and value), collection and expiry, then
    the gates' counts (`v2 end`). A history agrees when both ports printed the same lines and no
    gate failed: `B` and the head render the oracle's, the ranked ops are its, a follower reaches
    the head, and a tree's lazy retraction is the oracle's eager set.
    """

    # Every schema but a text's, whose v2 port is held by the engine parity (`v2`, `v2 rich`).
    SCHEMAS: ClassVar[tuple[str, ...]] = (
        "count",
        "cell",
        "set",
        "map",
        "list",
        "tree",
        "cycle",
        "doc",
        "ids",
        "optional",
    )
    # A gate's count that must be zero, and a pair that must agree (`passed/checked`).
    ZERO: ClassVar[tuple[str, ...]] = ("ops", "renders", "follower", "errors", "breaks")
    PAIRS: ClassVar[tuple[str, ...]] = ("b", "roots", "g4", "reopens")

    histories: tuple[tuple[str, tuple[str, ...], tuple[str, ...]], ...]

    @classmethod
    def decode(cls, rust: str, typescript: str) -> Fields:
        """Return each history's lines from both ports, keyed by the history's path."""
        ports = []
        for output in (rust, typescript):
            lines: dict[str, list[str]] = {}
            for line in output.splitlines():
                path, _, rest = line.partition(" ")
                if rest:
                    lines.setdefault(path, []).append(rest)
            ports.append(lines)
        rusts, scripts = ports
        return cls(
            tuple(
                (path, tuple(rusts.get(path, [])), tuple(scripts.get(path, [])))
                for path in sorted(set(rusts) | set(scripts))
            ),
        )

    @staticmethod
    def gates(lines: tuple[str, ...]) -> dict[str, str]:
        """Return the gates' counts a history ended on."""
        if not lines or not lines[-1].startswith("v2 end "):
            return {}
        return dict(field.partition("=")[::2] for field in lines[-1].split()[2:])

    @classmethod
    def clean(cls, lines: tuple[str, ...]) -> bool:
        gates = cls.gates(lines)
        if not gates or any(line.startswith("error") for line in lines):
            return False
        zero = all(gates.get(name, "1") == "0" for name in cls.ZERO)
        pairs = all(len(set(gates.get(name, "0/1").split("/"))) == 1 for name in cls.PAIRS)
        return zero and pairs

    @property
    def failures(self) -> list[str]:
        """The histories the ports part on, or a gate failed on."""
        return [
            path for path, rust, script in self.histories if rust != script or not self.clean(rust)
        ]

    def table(self) -> Table:
        """Return a row per schema: histories agreeing and clean, lines, and what collection did."""
        rows = []
        for schema in self.SCHEMAS:
            mine = [
                (rust, script)
                for path, rust, script in self.histories
                if path.rsplit("/", 1)[-1].startswith(f"{schema}-")
            ]
            if not mine:
                continue
            same = sum(rust == script for rust, script in mine)
            clean = sum(self.clean(rust) for rust, _ in mine)
            totals: dict[str, int] = {}
            for rust, _ in mine:
                for name, value in self.gates(rust).items():
                    if value.isdigit():
                        totals[name] = totals.get(name, 0) + int(value)
            rows.append(
                (
                    (schema, "label"),
                    (f"{same}/{len(mine)}", "best" if same == len(mine) else "fail"),
                    (f"{clean}/{len(mine)}", "best" if clean == len(mine) else "fail"),
                    (f"{sum(len(rust) for rust, _ in mine):,}", ""),
                    *(
                        (f"{totals.get(name, 0):,}", "")
                        for name in ("placements", "expired", "drops", "purges")
                    ),
                ),
            )
        return Table(
            ("schema", "same", "gates", "lines", "placements", "expired", "drops", "purges"),
            tuple(rows),
            title="v2 kinds parity: the field beside model A, Rust and TypeScript, line by line",
            right=frozenset(range(1, 8)),
        )
