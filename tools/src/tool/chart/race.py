from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

from rich.console import Group
from rich.text import Text

from tool.chart.bars import Bars
from tool.chart.hue import Hue
from tool.chart.lines import Lines

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.chart.chart import Chart
    from tool.suite.linear import Linear
    from tool.theme.theme import Theme


@dataclass(frozen=True, slots=True)
class Race:
    """One browser's Linear report as charts.

    Per workload and scale, a bar per subject in each phase; per workload, its line across the
    scales; and the bytes each subject stored at each scale.
    """

    report: Linear

    @property
    def title(self) -> str:
        return f"Linear race · {self.report.browser}"

    @property
    def charts(self) -> tuple[Chart, ...]:
        report = self.report
        charts: list[Chart] = [
            Bars(
                f"{workload} · {scale:,} issues",
                "ms",
                tuple(
                    (phase, tuple(report.measured(scale, workload, phase).items()))
                    for phase in report.phases(workload)
                ),
            )
            for workload in report.workloads
            for scale in report.scales
        ]
        if len(report.scales) > 1:
            charts.extend(self.lines(workload) for workload in report.workloads)
        stored = tuple(
            (f"{scale:,} issues", tuple(report.measured(scale, report.BYTES, "once").items()))
            for scale in report.scales
        )
        if any(entries for _, entries in stored):
            charts.append(Bars("stored size", "MiB", stored))
        return tuple(chart for chart in charts if self.drawn(chart))

    def lines(self, workload: str) -> Lines:
        """Return the workload's warm time (or its one pass) across scales, a line per subject."""
        report = self.report
        phase = "warm" if "warm" in report.phases(workload) else "once"
        scales = tuple(report.scales)
        measured = [report.measured(scale, workload, phase) for scale in scales]
        subjects = [
            name
            for name in report.subjects
            if not Hue.variant(name) and all(name in each for each in measured)
        ]
        return Lines(
            f"{workload} · {phase}, by scale",
            "ms",
            scales,
            tuple((name, tuple(each[name] for each in measured)) for name in subjects),
        )

    @staticmethod
    def drawn(chart: Chart) -> bool:
        if isinstance(chart, Bars):
            return any(entries for _, entries in chart.groups)
        return isinstance(chart, Lines) and bool(chart.series)

    def plot(self, theme: Theme, width: int) -> RenderableType:
        parts: list[RenderableType] = [Text(self.title, "head")]
        quiet = self.report.quiet
        if quiet is not None:
            parts.append(
                Text(
                    "quiet throughout" if quiet.get("quiet") else "not quiet while it measured",
                    "dim",
                ),
            )
        for chart in self.charts:
            parts.extend((Text(), chart.plot(theme, width)))
        return Group(*parts)

    def data(self) -> dict[str, Any]:
        return {
            **self.report.encode(),
            "charts": [chart.data() for chart in self.charts],
        }
