from dataclasses import dataclass
import json
from typing import Any, ClassVar

from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Parity:
    """The walker's two ports replaying the same traces, one JSON line per trace each.

    The ports are Rust (`crates/walker/examples/parity.rs`) and TypeScript (`bench/walker.ts`).

    A trace agrees when both emitted the same operations (count and digest), reached the same
    content, and rendered the same earlier versions from the head, each matching a replay to that
    version. Whether a replay reached the trace's recorded end is shown apart: a trace recorded
    under another tie-break (Diamond Types' author order) ends otherwise wherever two writers
    inserted into one gap concurrently, which the walker breaks by sequence.
    """

    KEYS: ClassVar[tuple[str, ...]] = (
        "outputs",
        "digest",
        "text",
        "renders",
        "renderDigest",
        "renderMatches",
    )

    mode: str
    pairs: tuple[tuple[dict[str, Any], dict[str, Any]], ...]

    @classmethod
    def decode(cls, mode: str, rust: str, typescript: str) -> Parity:
        """Return the pairs two runs' output lines make, trace by trace."""
        lines = [json.loads(line) for line in rust.splitlines() if line.strip()]
        others = [json.loads(line) for line in typescript.splitlines() if line.strip()]
        return cls(mode, tuple(zip(lines, others, strict=True)))

    @staticmethod
    def agrees(rust: dict[str, Any], typescript: dict[str, Any]) -> bool:
        return all(rust.get(key) == typescript.get(key) for key in Parity.KEYS) and bool(
            rust.get("renderMatches"),
        )

    @property
    def failures(self) -> list[str]:
        """The traces the two ports part on."""
        return [
            str(rust["trace"])
            for rust, typescript in self.pairs
            if not self.agrees(rust, typescript)
        ]

    def table(self, generated: str) -> Table:
        """Return a row per named trace, and one for the generated histories under `generated`."""
        rows: list[tuple[tuple[str, str], ...]] = []
        histories = [pair for pair in self.pairs if generated in str(pair[0]["trace"])]
        for rust, typescript in self.pairs:
            if generated in str(rust["trace"]):
                continue
            name = str(rust["trace"]).rsplit("/", 1)[-1].removesuffix(".json")
            rows.append(self.row(name, [(rust, typescript)]))
        if histories:
            rows.append(self.row(f"{len(histories)} generated histories", histories))
        return Table(
            ("trace", "events", "agree", "renders", "recorded end", "rust ms", "ts ms"),
            tuple(rows),
            title=f"Walker parity, {self.mode}: Rust and TypeScript, the same digests",
            right=frozenset({1, 3, 5, 6}),
        )

    def row(
        self,
        name: str,
        pairs: list[tuple[dict[str, Any], dict[str, Any]]],
    ) -> tuple[tuple[str, str], ...]:
        agree = sum(self.agrees(rust, typescript) for rust, typescript in pairs)
        ended = sum(bool(rust.get("end")) for rust, _ in pairs)
        return (
            (name, "label"),
            (f"{sum(int(rust['events']) for rust, _ in pairs):,}", ""),
            (f"{agree}/{len(pairs)}", "best" if agree == len(pairs) else "fail"),
            (f"{sum(int(rust['renders']) for rust, _ in pairs):,}", ""),
            (f"{ended}/{len(pairs)}", "" if ended == len(pairs) else "dim"),
            (f"{sum(float(rust['ms']) for rust, _ in pairs):,.0f}", ""),
            (f"{sum(float(typescript['ms']) for _, typescript in pairs):,.0f}", ""),
        )
