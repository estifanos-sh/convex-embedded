from dataclasses import dataclass
from enum import StrEnum
import io
import json
from typing import TYPE_CHECKING, ClassVar

from rich.color import Color
from rich.console import Console
from rich.terminal_theme import TerminalTheme
from rich.text import Text
from rich.theme import Theme as Styles

from tool.chart.page import Page
from tool.chart.race import Race

if TYPE_CHECKING:
    from pathlib import Path

    from tool.suite.linear import Linear
    from tool.theme.theme import Theme


class Kind(StrEnum):
    SVG = "svg"
    HTML = "html"
    JSON = "json"


@dataclass(frozen=True, slots=True)
class Export:
    """Bench reports written out: the terminal charts as SVG, the HTML report, or their data.

    The SVG is Rich's recording of the charts the Results screen draws, the same recording a
    Textual screenshot is, coloured by the theme's palette.
    """

    reports: tuple[Linear, ...]
    theme: Theme

    WIDTH: ClassVar[int] = 100

    def text(self, kind: Kind) -> str:
        if kind is Kind.HTML:
            return Page(self.reports).html()
        if kind is Kind.JSON:
            races = [Race(report).data() for report in self.reports]
            return json.dumps({"races": races}, indent=2) + "\n"
        return self.svg()

    def svg(self) -> str:
        palette = self.theme.palette
        console = Console(
            file=io.StringIO(),
            record=True,
            width=self.WIDTH,
            color_system="truecolor",
            force_terminal=True,
            theme=Styles(self.theme.styles),
        )
        for report in self.reports:
            console.print(Race(report).plot(self.theme, self.WIDTH - 2))
            console.print(Text())
        ink = [palette.background, palette.fail, palette.ok, palette.warn, palette.violet]
        ink += [palette.pink, palette.teal, palette.text]
        terminal = TerminalTheme(
            self.rgb(palette.background),
            self.rgb(palette.text),
            [self.rgb(colour) for colour in ink],
        )
        return console.export_svg(title="tool bench", theme=terminal)

    @staticmethod
    def rgb(colour: str) -> tuple[int, int, int]:
        red, green, blue = Color.parse(colour).get_truecolor()
        return red, green, blue

    def write(self, kind: Kind, path: Path) -> Path:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(self.text(kind))
        return path
