from dataclasses import dataclass

from rich.color import Color
from rich.style import Style
from rich.text import Text


@dataclass(frozen=True, slots=True)
class Gradient:
    """Colour stops, evenly spaced, interpolated in RGB."""

    stops: tuple[str, ...]

    def at(self, place: float) -> Color:
        """Return the colour `place` (0 to 1) along the gradient."""
        colours = [Color.parse(stop).get_truecolor() for stop in self.stops]
        if len(colours) == 1:
            return Color.from_triplet(colours[0])
        scaled = min(max(place, 0.0), 1.0) * (len(colours) - 1)
        index = min(int(scaled), len(colours) - 2)
        low, high = colours[index], colours[index + 1]
        part = scaled - index
        return Color.from_rgb(
            low.red + (high.red - low.red) * part,
            low.green + (high.green - low.green) * part,
            low.blue + (high.blue - low.blue) * part,
        )

    def text(self, text: str, *, bold: bool = False) -> Text:
        """Paint `text` one character at a time along the gradient."""
        painted = Text()
        last = max(len(text) - 1, 1)
        for index, character in enumerate(text):
            painted.append(character, Style(color=self.at(index / last), bold=bold))
        return painted
