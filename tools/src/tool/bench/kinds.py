from dataclasses import dataclass
from typing import ClassVar

from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Kinds:
    """Model A on the v2 field ported twice, run over the same concurrent histories, line by line.

    The ports are `crates/sequence/examples/kinds` and `bench/walker.ts kinds`. Each prints one line
    per event of a history (every record's and entry's bytes, every root a device or the
    deployment reached, every collection and every reopen of the head from its pages) and ends with
    whether every device converged and how many checks failed. A history agrees when both ports
    printed the same lines, it converged, no check failed and every reopen matched the head.
    """

    SCHEMAS: ClassVar[tuple[str, ...]] = (
        "count",
        "cell",
        "set",
        "map",
        "text",
        "rich",
        "list",
        "tree",
        "cycle",
        "doc",
        "ids",
        "optional",
    )
    # Histories per schema: (seed, steps, writers), two to eight writers.
    HISTORIES: ClassVar[tuple[tuple[int, int, int], ...]] = tuple(
        (seed, 250, seed % 7 + 2) for seed in range(2, 16)
    )

    histories: tuple[tuple[str, tuple[str, ...], tuple[str, ...]], ...]

    @classmethod
    def decode(cls, rust: str, typescript: str) -> Kinds:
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
    def agrees(rust: tuple[str, ...], typescript: tuple[str, ...]) -> bool:
        if not rust or rust != typescript or not rust[-1].startswith("end "):
            return False
        fields = dict(field.partition("=")[::2] for field in rust[-1].split()[1:])
        reopened, _, reopens = fields.get("reopens", "0/1").partition("/")
        return (
            fields.get("converged") == "true"
            and fields.get("errors") == "0"
            and reopened == reopens
        )

    @property
    def failures(self) -> list[str]:
        """The histories the ports part on, or that did not converge."""
        return [path for path, rust, script in self.histories if not self.agrees(rust, script)]

    def table(self) -> Table:
        """Return a row per schema: histories agreeing, lines, and the outcomes they settled."""
        rows = []
        for schema in self.SCHEMAS:
            mine = [
                (rust, script)
                for path, rust, script in self.histories
                if path.rsplit("/", 1)[-1].startswith(f"{schema}-")
            ]
            if not mine:
                continue
            agree = sum(self.agrees(rust, script) for rust, script in mine)
            totals: dict[str, int] = {}
            for rust, _ in mine:
                for field in rust[-1].split()[1:] if rust else ():
                    name, _, value = field.partition("=")
                    if value.isdigit():
                        totals[name] = totals.get(name, 0) + int(value)
            rows.append(
                (
                    (schema, "label"),
                    (f"{agree}/{len(mine)}", "best" if agree == len(mine) else "fail"),
                    (f"{sum(len(rust) for rust, _ in mine):,}", ""),
                    *(
                        (f"{totals.get(name, 0):,}", "")
                        for name in ("merge", "head", "archived", "drops", "purges")
                    ),
                ),
            )
        return Table(
            ("schema", "agree", "lines", "merge", "head", "archived", "drops", "purges"),
            tuple(rows),
            title="Kinds parity: Rust and TypeScript, model A on the v2 field, 2-8 writers",
            right=frozenset(range(1, 8)),
        )
