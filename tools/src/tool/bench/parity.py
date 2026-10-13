from dataclasses import dataclass
import json
from typing import Any, ClassVar

from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Parity:
    """The walker's ports replaying the same traces, one JSON line per trace each.

    The ports are Rust built natively and for `wasm32-wasip1` (`crates/sequence/examples/parity.rs`,
    the WebAssembly build run under Node's WASI) and TypeScript (`bench/walker.ts`).

    A trace agrees when every port emitted the same operations (count and digest), reached the
    same content, and rendered the same earlier versions from the head, each matching a replay to
    that version. Whether a replay reached the trace's recorded end is shown apart: a trace
    recorded under another tie-break (Diamond Types' author order) ends otherwise wherever two
    writers inserted into one gap concurrently, which the walker breaks by sequence.
    """

    PORTS: ClassVar[tuple[str, ...]] = ("native", "wasm", "ts")
    KEYS: ClassVar[tuple[str, ...]] = (
        "outputs",
        "digest",
        "text",
        "renders",
        "renderDigest",
        "renderMatches",
    )

    mode: str
    traces: tuple[tuple[dict[str, Any], ...], ...]

    @classmethod
    def decode(cls, mode: str, *outputs: str) -> Parity:
        """Return each trace's line from every port's output, in `PORTS` order."""
        lines = [
            [json.loads(line) for line in output.splitlines() if line.strip()] for output in outputs
        ]
        return cls(mode, tuple(zip(*lines, strict=True)))

    @staticmethod
    def agrees(lines: tuple[dict[str, Any], ...]) -> bool:
        first = lines[0]
        return all(
            all(line.get(key) == first.get(key) for key in Parity.KEYS)
            and bool(line.get("renderMatches"))
            for line in lines
        )

    @property
    def failures(self) -> list[str]:
        """The traces the ports part on."""
        return [str(lines[0]["trace"]) for lines in self.traces if not self.agrees(lines)]

    def table(self, generated: str) -> Table:
        """Return a row per named trace, and one for the generated histories under `generated`."""
        rows: list[tuple[tuple[str, str], ...]] = []
        histories = [lines for lines in self.traces if generated in str(lines[0]["trace"])]
        for lines in self.traces:
            if generated in str(lines[0]["trace"]):
                continue
            name = str(lines[0]["trace"]).rsplit("/", 1)[-1].removesuffix(".json")
            rows.append(self.row(name, [lines]))
        if histories:
            rows.append(self.row(f"{len(histories)} generated histories", histories))
        ports = tuple(f"{port} ms" for port in self.PORTS)
        return Table(
            ("trace", "events", "agree", "renders", "recorded end", *ports),
            tuple(rows),
            title=f"Walker parity, {self.mode}: Rust native and wasm and TypeScript, one digest",
            right=frozenset({1, 3, *range(5, 5 + len(ports))}),
        )

    def row(
        self,
        name: str,
        traces: list[tuple[dict[str, Any], ...]],
    ) -> tuple[tuple[str, str], ...]:
        agree = sum(self.agrees(lines) for lines in traces)
        ended = sum(bool(lines[0].get("end")) for lines in traces)
        times = tuple(
            (f"{sum(float(lines[port]['ms']) for lines in traces):,.0f}", "")
            for port in range(len(self.PORTS))
        )
        return (
            (name, "label"),
            (f"{sum(int(lines[0]['events']) for lines in traces):,}", ""),
            (f"{agree}/{len(traces)}", "best" if agree == len(traces) else "fail"),
            (f"{sum(int(lines[0]['renders']) for lines in traces):,}", ""),
            (f"{ended}/{len(traces)}", "" if ended == len(traces) else "dim"),
            *times,
        )
