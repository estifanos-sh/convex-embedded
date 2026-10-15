from dataclasses import dataclass
import json
from typing import Any, ClassVar

from tool.core.table import Table


@dataclass(frozen=True, slots=True)
class Engine:
    """The v2 engine's ports driving the same traces, one JSON line per trace each (G14).

    The ports are Rust built natively and for `wasm32-wasip1` (`crates/sequence/examples/parity.rs
    v2`, the WebAssembly build run under Node's WASI) and TypeScript (`bench/walker.ts v2`), each
    typing a trace's transactions as records of `writers` devices with `k` in flight
    (`bench/walker/v2.ts`). A trace agrees when every port placed the same canonical ops (count and
    digest) and reached the same text and view root, no device placed its own record otherwise than
    the head did, every device converged on the head, the head's order and view pages encode to the
    same bytes, and its root read after every placement, at seeded batch ends and once at the end
    agrees at every seq. Both ports drop and purge at the head as the race collects (`dropped`,
    `purged`), and every device applies the drops. The TypeScript port also places every record
    on a head it reopens from its pages and loads as placement asks, as the deployment does, which
    must part from the head on nothing (`lazy`).
    """

    PORTS: ClassVar[tuple[str, ...]] = ("native", "wasm", "ts")
    KEYS: ClassVar[tuple[str, ...]] = (
        "records",
        "ops",
        "digest",
        "edits",
        "text",
        "root",
        "roots",
        "rootsRead",
        "pages",
        "parted",
        "dropped",
        "purged",
    )

    config: str
    traces: tuple[tuple[dict[str, Any], ...], ...]

    @classmethod
    def decode(cls, config: str, *outputs: str) -> Engine:
        """Return each trace's line from every port's output, in `PORTS` order."""
        lines = [
            [json.loads(line) for line in output.splitlines() if line.strip()] for output in outputs
        ]
        return cls(config, tuple(zip(*lines, strict=True)))

    @staticmethod
    def agrees(lines: tuple[dict[str, Any], ...]) -> bool:
        first = lines[0]
        writers = first.get("writers")
        return all(
            all(line.get(key) == first.get(key) for key in Engine.KEYS)
            and line.get("parted") == 0
            and line.get("rootsParted") == 0
            and line.get("lazy", 0) == 0
            and line.get("converged") == f"{writers}/{writers}"
            for line in lines
        )

    @property
    def failures(self) -> list[str]:
        """The traces the ports part on, or on which a device parted or did not converge."""
        return [str(lines[0]["trace"]) for lines in self.traces if not self.agrees(lines)]

    @property
    def differing(self) -> int:
        """Traces whose digests differ between the ports."""
        return sum(
            any(line.get(key) != lines[0].get(key) for line in lines for key in Engine.KEYS)
            for lines in self.traces
        )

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
            ("trace", "records", "ops", "agree", "converged", *ports),
            tuple(rows),
            title=f"v2 engine parity, {self.config}: Rust native and wasm and TypeScript",
            right=frozenset({1, 2, *range(5, 5 + len(ports))}),
        )

    def row(
        self,
        name: str,
        traces: list[tuple[dict[str, Any], ...]],
    ) -> tuple[tuple[str, str], ...]:
        agree = sum(self.agrees(lines) for lines in traces)
        converged = sum(
            lines[0].get("converged") == f"{lines[0].get('writers')}/{lines[0].get('writers')}"
            for lines in traces
        )
        times = tuple(
            (f"{sum(float(lines[port]['ms']) for lines in traces):,.0f}", "")
            for port in range(len(self.PORTS))
        )
        return (
            (name, "label"),
            (f"{sum(int(lines[0]['records']) for lines in traces):,}", ""),
            (f"{sum(int(lines[0]['ops']) for lines in traces):,}", ""),
            (f"{agree}/{len(traces)}", "best" if agree == len(traces) else "fail"),
            (f"{converged}/{len(traces)}", "" if converged == len(traces) else "fail"),
            *times,
        )
