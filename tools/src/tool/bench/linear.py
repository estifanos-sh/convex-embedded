from dataclasses import dataclass, field
import json
import statistics
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable
    from pathlib import Path

    from tool.core.table import Cell

type Key = tuple[int, str, str]
type Rows = list[dict[str, Any]]


@dataclass(frozen=True, slots=True)
class Stat:
    """One cell: the median of a value across trials, and its spread."""

    median: float
    low: float
    high: float
    trials: int
    # Whether any trial behind it ran on a quiet machine.
    valid: bool

    # A lead smaller than this share of the runner-up is a tie, whatever the spreads.
    TIE: ClassVar[float] = 0.05

    def text(self) -> str:
        digits = 1 if self.median < 10 else 0  # noqa: PLR2004 -- a small value keeps a decimal
        spread = f" [{self.low:,.{digits}f}..{self.high:,.{digits}f}]" if self.trials > 1 else ""
        return f"{self.median:,.{digits}f}{spread}{'' if self.valid else ' !'}"

    def beats(self, other: Stat) -> bool:
        """Whether this lower value leads `other` past the tie threshold and both spreads."""
        return self.high < other.low and other.median - self.median > self.TIE * other.median


@dataclass(frozen=True, slots=True)
class Linear:
    """One host's Linear bench report: every run's rows, checks and the subjects' certificates.

    A browser report gathers every trial's runs (`tool bench`): each row carries its trial and
    whether its run was quiet, and each comparison shows the median across the quiet trials with
    the range of the trial values beside it, `!` marking a cell with no quiet trial behind it. A
    Node or mobile report is one run. Memory is reported, never gated.
    """

    MIB: ClassVar[int] = 1024 * 1024
    READS: ClassVar[frozenset[str]] = frozenset({"hydrate", "list", "filter", "point", "detail"})
    FEATURES: ClassVar[frozenset[str]] = frozenset(
        {
            "text",
            "items",
            "items-bound",
            "page",
            "file-store",
            "file-get-all",
            "file-get",
            "file-url",
        },
    )
    RANKED: ClassVar[frozenset[str]] = frozenset({"product", "engine"})

    browser: str
    rows: tuple[dict[str, Any], ...]
    seed: int = 0
    checks: tuple[dict[str, Any], ...] = ()
    certificates: dict[str, dict[str, Any]] = field(default_factory=dict)
    runs: tuple[dict[str, Any], ...] = ()

    @classmethod
    def open(cls, path: Path) -> Linear | None:
        """Read a report the bench wrote, or `None` when it wrote none or another shape."""
        try:
            return cls.decode(json.loads(path.read_text()))
        except OSError, ValueError:
            return None

    @classmethod
    def decode(cls, loaded: object) -> Linear | None:
        """Return the report `loaded` holds, or `None` for any other shape."""
        if not isinstance(loaded, dict):
            return None
        try:
            rows = tuple(loaded["rows"])
            for row in rows:
                int(row["scale"]), str(row["subject"]), str(row["workload"]), str(row["phase"])
                float(row["ms"])
            return cls(
                str(loaded["browser"]),
                rows,
                int(loaded.get("seed", 0)),
                tuple(loaded.get("checks", ())),
                dict(loaded.get("certificates", {})),
                tuple(loaded.get("runs", ())),
            )
        except KeyError, TypeError, ValueError:
            return None

    def refusals(self) -> list[str]:
        """Return each row that wrote past a bound on purpose, with the refusal it was answered."""
        return list(
            dict.fromkeys(
                f"{row['subject']} {row['workload']} at {int(row['scale']):,}: {row['refusal']}"
                for row in self.rows
                if isinstance(row.get("refusal"), str)
            ),
        )

    def noise(self) -> list[str]:
        """Return a line for each run the machine was not quiet through."""
        return [
            f"not quiet: trial {run['trial']} {run['subject']} {run['mode']}: other work at "
            f"{run['machine']['medianCpu']}% of a core (max {run['machine']['maxCpu']}%)"
            + "".join(f"; {heavy}" for heavy in run["machine"]["heavy"])
            for run in self.runs
            if not run.get("machine", {}).get("quiet", True)
        ]

    def failures(self) -> list[str]:
        """Return each failed correctness check and each run that did not finish."""
        failed = [
            f"{check['subject']} at {int(check['scale']):,} failed {check['check']}: "
            f"{check['detail']}"
            for check in self.checks
            if not check.get("pass")
        ]
        failed += [
            f"{run['subject']} {run['mode']} (trial {run['trial']}) exited {run['code']}"
            for run in self.runs
            if run.get("code", 0) != 0
        ]
        return failed

    @property
    def subjects(self) -> list[str]:
        return list(dict.fromkeys(row["subject"] for row in self.rows))

    def ranked(self, subject: str) -> bool:
        """Whether a subject competes: a product, or the engine labelled engine-level."""
        role = self.certificates.get(subject, {}).get("role", "product")
        return role in self.RANKED

    def label(self, subject: str) -> str:
        certificate = self.certificates.get(subject, {})
        tags = [
            "engine-level" if certificate.get("role") == "engine" else "",
            "main thread" if certificate.get("thread") == "main" else "",
        ]
        named = ", ".join(tag for tag in tags if tag)
        return f"{subject} ({named})" if named else subject

    def tables(self) -> list[Table]:
        """Return every table of the report: correctness, the ranked comparisons, diagnostics."""
        made = [
            self.correctness(),
            self.compare(
                lambda row: row["workload"] == "startup",
                self.total,
                f"Startup, {self.browser} (ms from before the module's import through its first "
                "list, with import/open/query; cold: a fresh profile and an empty store; "
                "storage-cold: a new browser process on the store)",
                parts=("import", "open", "query"),
            ),
            self.compare(
                lambda row: row["workload"] in {"load", "stored-bytes", "logical-bytes"},
                self.load_value,
                f"Load, {self.browser} (ms for every transaction and the durable close, with the "
                "close; stored and logical bytes in MiB)",
                parts=("close",),
                ranks=lambda key: key[1] == "load",
            ),
            self.compare(
                lambda row: row["workload"] == "write" and row["phase"] == "strict",
                self.per_op,
                f"Writes, strict, {self.browser} (µs a write, its median: each acknowledged only "
                "once a persistence fence covers it)",
            ),
            self.compare(
                lambda row: row["workload"] == "write" and row["phase"] == "grouped",
                self.amortized,
                f"Writes, grouped, {self.browser} (µs a write over the run: the same transactions "
                "and one fence in the timer, with the fence's ms)",
                parts=("fence",),
            ),
            self.compare(
                lambda row: row["workload"] in self.READS,
                self.read_value,
                f"Reads, {self.browser} (µs an operation, its median; hydrate: ms for every issue)",
            ),
            self.thread(),
            self.memory(),
            self.diagnostics(),
            self.features(),
        ]
        return [table for table in made if table is not None and table.rows]

    def correctness(self) -> Table:
        """Return each subject's checks at each scale: passed of run, and the first failure."""
        grouped: dict[tuple[str, int], Rows] = {}
        for check in self.checks:
            grouped.setdefault((str(check["subject"]), int(check["scale"])), []).append(check)
        rows = tuple(
            (
                (subject, "label"),
                (f"{scale:,}", "dim"),
                (f"{sum(bool(check['pass']) for check in checks)}/{len(checks)}", ""),
                self.verdict(checks),
            )
            for (subject, scale), checks in grouped.items()
        )
        return Table(
            ("subject", "scale", "passed", "verdict"),
            rows,
            title=f"Correctness, {self.browser}: every answer against the oracle's, by digest",
            right=frozenset({1, 2}),
        )

    @staticmethod
    def verdict(checks: Rows) -> Cell:
        for check in checks:
            if not check["pass"]:
                return (f"FAIL {check['check']}: {str(check['detail'])[:80]}", "fail")
        return ("pass", "best")

    @staticmethod
    def total(row: dict[str, Any]) -> float:
        return float(row["ms"])

    def load_value(self, row: dict[str, Any]) -> float:
        if str(row["workload"]).endswith("-bytes"):
            return float(row["ms"]) / self.MIB
        return float(row["ms"])

    @staticmethod
    def per_op(row: dict[str, Any]) -> float:
        per = row.get("perOp")
        return float(per["median"]) if isinstance(per, dict) else 0.0

    @staticmethod
    def amortized(row: dict[str, Any]) -> float:
        return float(row["ms"]) * 1000 / max(1, int(row["ops"]))

    def read_value(self, row: dict[str, Any]) -> float:
        return float(row["ms"]) if row["workload"] == "hydrate" else self.per_op(row)

    def thread(self) -> Table | None:
        """Return what each workload cost the page's main thread, in a pass of its own."""
        cells: dict[Key, dict[str, str]] = {}
        for row in self.contending():
            cost = row.get("mainThread")
            if isinstance(cost, dict) and row.get("trial", 0) == 0:
                cells.setdefault(self.key(row), {})[row["subject"]] = self.cost(cost)
        return self.text_table(
            cells,
            self.contenders(),
            f"Main-thread cost, {self.browser} (the first trial's probe pass: busy ms and share "
            "of the pass, the longest wait an input would have had, long tasks where reported)",
        )

    @staticmethod
    def cost(cost: dict[str, Any]) -> str:
        share = 100 * float(cost["busyMs"]) / max(1e-9, float(cost["wallMs"]))
        tasks = cost.get("longTasks")
        long = "" if tasks is None else f" lt {tasks}/{float(cost['longTaskMs']):,.0f}ms"
        busy = float(cost["busyMs"])
        return f"{busy:,.0f}ms {share:.0f}% max {float(cost['maxGapMs']):,.0f}ms{long}"

    def memory(self) -> Table | None:
        """Return each contender's memory after each workload in its first trial, in MiB."""
        cells: dict[Key, dict[str, str]] = {}
        for row in self.contending():
            text = self.peak(row.get("memory"))
            if text is not None and row.get("trial", 0) == 0:
                cells.setdefault(self.key(row), {})[row["subject"]] = text
        return self.text_table(
            cells,
            self.contenders(),
            f"Memory, {self.browser} ({self.measured})",
        )

    def diagnostics(self) -> Table | None:
        """Return the unranked subjects' rows: the hand-coded oracle and the dev and heap builds."""
        subjects = [subject for subject in self.subjects if not self.ranked(subject)]
        cells: dict[Key, dict[str, str]] = {}
        for row in self.rows:
            if row["subject"] in subjects and row["workload"] not in self.FEATURES:
                cells.setdefault(self.key(row), {})[row["subject"]] = self.plain(row)
        return self.text_table(
            cells,
            subjects,
            f"Diagnostics, {self.browser} (never ranked; ms, a median µs an operation in "
            "brackets, bytes in MiB; each trial's value, the last shown)",
        )

    def features(self) -> Table | None:
        """Return the embedded-only field and file workloads: unranked, with their counts."""
        cells: dict[Key, dict[str, str]] = {}
        for row in self.rows:
            if row["workload"] in self.FEATURES:
                cells.setdefault(self.key(row), {})[row["subject"]] = (
                    f"{int(row['ops']):,} ops {self.plain(row)}"
                )
        subjects = [
            subject for subject in self.subjects if any(subject in m for m in cells.values())
        ]
        return self.text_table(
            cells,
            subjects,
            f"Feature diagnostics, {self.browser} (embedded only, never ranked; ms, a median µs "
            "an operation in brackets)",
        )

    def table(self) -> Table:
        """Return every row as text, a column per subject: the one table of a Node or device run."""
        cells: dict[Key, dict[str, str]] = {}
        for row in self.rows:
            cells.setdefault(self.key(row), {})[row["subject"]] = self.plain(row)
        made = self.text_table(
            cells,
            self.subjects,
            f"Linear bench, {self.browser} (ms; a median µs an operation in brackets; "
            "bytes in MiB)",
        )
        return made or Table(("scale", "workload", "phase"), ())

    def plain(self, row: dict[str, Any]) -> str:
        if isinstance(row.get("rejected"), str):
            return "n/c"
        if str(row["workload"]).endswith("-bytes"):
            return f"{float(row['ms']) / self.MIB:.1f}"
        per = row.get("perOp")
        each = f" [{float(per['median']):,.0f}µs]" if isinstance(per, dict) else ""
        return f"{float(row['ms']):,.1f}{each}"

    @staticmethod
    def key(row: dict[str, Any]) -> Key:
        return (int(row["scale"]), str(row["workload"]), str(row["phase"]))

    def contenders(self) -> list[str]:
        return [subject for subject in self.subjects if self.ranked(subject)]

    def contending(self) -> Iterable[dict[str, Any]]:
        ranked = set(self.contenders())
        return (row for row in self.rows if row["subject"] in ranked)

    def compare(
        self,
        chosen: Callable[[dict[str, Any]], bool],
        value: Callable[[dict[str, Any]], float],
        title: str,
        *,
        parts: tuple[str, ...] = (),
        ranks: Callable[[Key], bool] = lambda _: True,
    ) -> Table | None:
        """Return the contenders' chosen rows: a cell per subject, the leader marked past a tie."""
        grouped: dict[Key, dict[str, Rows]] = {}
        for row in self.contending():
            if chosen(row):
                grouped.setdefault(self.key(row), {}).setdefault(row["subject"], []).append(row)
        if not grouped:
            return None
        subjects = self.contenders()
        rows = tuple(
            (
                (f"{key[0]:,}", "dim"),
                (key[1], "label"),
                (key[2], "dim"),
                *self.cells(measured, subjects, value, parts, ranks=ranks(key)),
            )
            for key, measured in grouped.items()
        )
        return Table(
            ("scale", "workload", "phase", *(self.label(subject) for subject in subjects)),
            rows,
            title=title,
            caption=(
                "the median across trials [the trials' range]; * leads every other range and by "
                f"over {Stat.TIE:.0%}; ! no quiet trial; n/c the subject cannot certify this tier"
            ),
            right=frozenset({0, *range(3, 3 + len(subjects))}),
        )

    def cells(
        self,
        measured: dict[str, Rows],
        subjects: list[str],
        value: Callable[[dict[str, Any]], float],
        parts: tuple[str, ...],
        *,
        ranks: bool,
    ) -> tuple[Cell, ...]:
        stats = {
            subject: self.stat(rows, value)
            for subject, rows in measured.items()
            if not any(isinstance(row.get("rejected"), str) for row in rows)
        }
        leader = self.leader(stats) if ranks else None
        cells: list[Cell] = []
        for subject in subjects:
            if subject not in measured:
                cells.append(("-", "dim"))
            elif subject not in stats:
                cells.append(("n/c", "dim"))
            else:
                text = stats[subject].text() + self.parted(measured[subject], parts)
                cells.append((f"{text} *", "best") if subject == leader else (text, ""))
        return tuple(cells)

    @staticmethod
    def parted(rows: Rows, parts: tuple[str, ...]) -> str:
        """Return the median of each named part across the trials, as `(a/b/c)`."""
        if not any(part in row.get("parts", {}) for row in rows for part in parts):
            return ""
        medians = [
            statistics.median(float(row.get("parts", {}).get(part, 0)) for row in rows)
            for part in parts
        ]
        return f" ({'/'.join(f'{median:,.0f}' for median in medians)})"

    @staticmethod
    def stat(rows: Rows, value: Callable[[dict[str, Any]], float]) -> Stat:
        """Return the median of the quiet trials' values, or of every trial's when none was."""
        quiet = [row for row in rows if row.get("valid", True)]
        values = [value(row) for row in quiet or rows]
        return Stat(statistics.median(values), min(values), max(values), len(values), bool(quiet))

    @staticmethod
    def leader(stats: dict[str, Stat]) -> str | None:
        """Return the subject whose value beats every other's, or `None` when any two tie."""
        if len(stats) < 2:  # noqa: PLR2004 -- a lead needs a runner-up
            return None
        best = min(stats, key=lambda subject: stats[subject].median)
        others = [stat for subject, stat in stats.items() if subject != best]
        return best if all(stats[best].beats(other) for other in others) else None

    def text_table(
        self,
        cells: dict[Key, dict[str, str]],
        subjects: list[str],
        title: str,
    ) -> Table | None:
        if not cells or not subjects:
            return None
        rows = tuple(
            (
                (f"{scale:,}", "dim"),
                (workload, "label"),
                (phase, "dim"),
                *(
                    (measured.get(subject, "-"), "" if subject in measured else "dim")
                    for subject in subjects
                ),
            )
            for (scale, workload, phase), measured in cells.items()
        )
        return Table(
            ("scale", "workload", "phase", *(self.label(subject) for subject in subjects)),
            rows,
            title=title,
            right=frozenset({0, *range(3, 3 + len(subjects))}),
        )

    @property
    def measured(self) -> str:
        """Return what a memory cell holds, as its table's title names it."""
        if self.browser in {"ios", "android"}:
            return "MiB: the app's footprint (iOS) or resident set (Android), then its peak"
        if self.browser in {"node", "bun"}:
            return (
                "MiB: physical footprint / its peak (Linux: PSS / USS), V8 heapUsed / heapTotal, "
                "the addon's heap peak, rss / maxRSS"
            )
        return (
            "MiB, the first trial: a worker's WASM memory, the page's (a main-thread engine), "
            "the module's heap peak, and the page's JS above the harness's own (Chromium)"
        )

    @classmethod
    def peak(cls, memory: object) -> str | None:
        """Return a row's memory in MiB as a cell's text, or `None` when it read none."""
        if not isinstance(memory, dict):
            return None
        device = memory.get("device")
        if isinstance(device, dict):
            return f"{cls.mib(device.get('current'))} / peak {cls.mib(device.get('peak'))}"
        process = memory.get("process")
        if isinstance(process, dict):
            return cls.process(process, memory.get("heap"))
        parts: list[str] = []
        for name, label in (("wasmBytes", "wasm"), ("pageWasmBytes", "page wasm")):
            if isinstance(memory.get(name), int | float):
                parts.append(f"{label} {cls.mib(memory[name])}")
        heap = memory.get("heap")
        if isinstance(heap, dict):
            parts.append(f"heap {cls.mib(heap.get('peak'))}")
        js = memory.get("jsBytes")
        if isinstance(js, int | float):
            parts.append(f"js +{cls.mib(js - float(memory.get('jsBaseline') or 0))}")
        return " ".join(parts) or None

    @classmethod
    def process(cls, process: dict[str, Any], heap: object) -> str:
        physical = ("pss", "uss") if "pss" in process else ("footprint", "footprintPeak")
        parts = [
            " / ".join(cls.mib(process.get(name)) for name in physical),
            f"v8 {cls.mib(process.get('heapUsed'))} / {cls.mib(process.get('heapTotal'))}",
        ]
        if isinstance(heap, dict):
            parts.append(f"heap {cls.mib(heap.get('peak'))}")
        parts.append(f"rss {cls.mib(process.get('rss'))} / {cls.mib(process.get('maxRss'))}")
        return " ".join(parts)

    @classmethod
    def mib(cls, value: object) -> str:
        return f"{value / cls.MIB:.1f}" if isinstance(value, int | float) else "-"
