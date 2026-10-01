from dataclasses import dataclass, fields
from html import escape
from typing import TYPE_CHECKING, ClassVar

from tool.chart.hue import Hue
from tool.chart.race import Race
from tool.theme.theme import Theme

if TYPE_CHECKING:
    from tool.suite.linear import Linear
    from tool.theme.palette import Palette


@dataclass(frozen=True, slots=True)
class Page:
    """A self-contained HTML report of bench races: inline SVG charts and a table per browser.

    Its colours are the theme's palette tokens as CSS variables, light and dark, so the page and
    the terminal draw from one palette; it follows the reader's colour scheme and can be flipped.
    """

    reports: tuple[Linear, ...]

    STYLE: ClassVar[str] = """
    body { margin: 0; background: var(--background); color: var(--text);
      font: 14px/1.5 ui-sans-serif, system-ui, -apple-system, sans-serif; }
    main { max-width: 760px; margin: 0 auto; padding: 32px 16px 64px; }
    header { display: flex; align-items: baseline; justify-content: space-between; gap: 16px; }
    h1 { font-size: 20px; margin: 0; color: var(--strong); }
    h1 span { background: linear-gradient(90deg, var(--violet), var(--pink));
      -webkit-background-clip: text; background-clip: text; color: transparent; }
    h2 { font-size: 16px; margin: 40px 0 4px; color: var(--violet); }
    h3 { font-size: 13px; margin: 24px 0 6px; color: var(--strong); font-weight: 600; }
    h3 small { color: var(--muted); font-weight: 400; margin-left: 8px; }
    p.note { color: var(--muted); margin: 0; }
    button { background: var(--surface); color: var(--subtle); border: 1px solid var(--border);
      border-radius: 6px; padding: 4px 10px; font: inherit; cursor: pointer; }
    svg.chart { display: block; width: 100%; height: auto; overflow: visible;
      font: 11px ui-monospace, SFMono-Regular, Menlo, monospace; }
    .label { fill: var(--text); } .value { fill: var(--subtle); } .muted { fill: var(--muted); }
    .best { fill: var(--strong); font-weight: 700; }
    .track { fill: var(--surface); } .grid { stroke: var(--border); stroke-width: 1; }
    .line { fill: none; stroke-width: 2; } .dot { stroke: var(--background); stroke-width: 2; }
    path.floor, .dot.floor { fill: var(--muted); } .line.floor { stroke: var(--muted); }
    .key.floor { fill: var(--muted); }
    details { margin-top: 24px; } summary { color: var(--subtle); cursor: pointer; }
    table { border-collapse: collapse; width: 100%; margin-top: 8px;
      font: 12px ui-monospace, SFMono-Regular, Menlo, monospace; }
    th { text-align: left; color: var(--muted); font-weight: 400;
      border-bottom: 1px solid var(--border); padding: 4px 8px; }
    td { padding: 2px 8px; color: var(--subtle); } td.n { text-align: right; color: var(--text); }
    .scroll { overflow-x: auto; }
    """
    TOGGLE: ClassVar[str] = """
    document.querySelector("#theme").addEventListener("click", () => {
      const root = document.documentElement;
      const dark = root.dataset.theme
        ? root.dataset.theme === "dark"
        : matchMedia("(prefers-color-scheme: dark)").matches;
      root.dataset.theme = dark ? "light" : "dark";
    });
    """

    @staticmethod
    def tokens(palette: Palette) -> str:
        """Return the palette as CSS variables, each series also as the class its marks wear."""
        names = [field.name for field in fields(palette) if field.name not in {"dark", "series"}]
        lines = [f"--{name}: {getattr(palette, name)};" for name in names]
        lines += [f"--s{index}: {colour};" for index, colour in enumerate(palette.series)]
        return " ".join(lines)

    @classmethod
    def series(cls) -> str:
        count = len(Theme.DARK.series)
        return (
            "\n".join(
                f"path.s{index}, .dot.s{index}, .key.s{index} {{ fill: var(--s{index}); }} "
                f".line.s{index} {{ stroke: var(--s{index}); }}"
                for index in range(count)
            )
            + "\n"
            + "\n".join(
                f"path.s{index}, .dot.s{index}, .key.s{index} {{ fill: var(--s{count - 1}); }} "
                f".line.s{index} {{ stroke: var(--s{count - 1}); }}"
                for index in range(count, len(Hue.ORDER) + 1)
            )
        )

    def html(self) -> str:
        light, dark = self.tokens(Theme.LIGHT), self.tokens(Theme.DARK)
        css = (
            f":root {{ color-scheme: light dark; {light} }}\n"
            "@media (prefers-color-scheme: dark) { "
            f":root:not([data-theme=light]) {{ {dark} }} }}\n"
            f':root[data-theme="dark"] {{ {dark} }}\n:root[data-theme="light"] {{ {light} }}\n'
            f"{self.STYLE}\n{self.series()}"
        )
        sections = "".join(self.section(report) for report in self.reports)
        return (
            '<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
            '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
            "<title>Linear store race</title>\n"
            f"<style>{css}</style>\n</head>\n<body>\n<main>\n"
            "<header><h1><span>tool bench</span> · Linear store race</h1>"
            '<button id="theme" type="button">light / dark</button></header>\n'
            '<p class="note">Milliseconds and MiB; shorter is faster. ◆ marks each group\'s '
            "fastest contender; the OPFS floor, in grey, is the storage beneath them all and "
            "never wins.</p>\n"
            f"{sections}</main>\n<script>{self.TOGGLE}</script>\n</body>\n</html>\n"
        )

    @staticmethod
    def section(report: Linear) -> str:
        race = Race(report)
        charts = "".join(
            f"<h3>{escape(chart.title)}<small>{escape(chart.unit)}</small></h3>{chart.svg()}"
            for chart in race.charts
        )
        rows = "".join(
            "<tr>"
            f"<td>{int(row['scale']):,}</td><td>{escape(str(row['subject']))}</td>"
            f"<td>{escape(str(row['workload']))}</td><td>{escape(str(row['phase']))}</td>"
            f'<td class="n">{float(row["ms"]):,.1f}</td>'
            "</tr>"
            for row in report.rows
        )
        return (
            f"<section><h2>{escape(report.browser)}</h2>{charts}"
            '<details><summary>every row</summary><div class="scroll"><table>'
            "<tr><th>scale</th><th>subject</th><th>workload</th><th>phase</th>"
            f"<th>ms or bytes</th></tr>{rows}</table></div></details></section>\n"
        )
