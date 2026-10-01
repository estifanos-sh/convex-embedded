from typing import ClassVar


class Glyph:
    """The one-cell marks `tool` draws, none of them from a Nerd Font."""

    SPINNER: ClassVar[str] = "⣾⣽⣻⢿⡿⣟⣯⣷"
    OK: ClassVar[str] = "✓"
    FAIL: ClassVar[str] = "✕"
    WAIT: ClassVar[str] = "⧗"
    HIT: ClassVar[str] = "○"
    QUEUED: ClassVar[str] = "·"
    HELD: ClassVar[str] = "●"
    PARTIAL: ClassVar[str] = "◐"
    FREE: ClassVar[str] = "○"
    CURSOR: ClassVar[str] = "\u203a"
    WARN: ClassVar[str] = "!"
    # The fastest contender in a bench chart.
    BEST: ClassVar[str] = "◆"
    RULE: ClassVar[str] = "─"
    GUTTER: ClassVar[str] = "│"
    TOP: ClassVar[str] = "╭─"
    BOTTOM: ClassVar[str] = "╰─"
    # A folded failure's repeat count and the words its repeats differ in.
    TIMES: ClassVar[str] = "\N{MULTIPLICATION SIGN}"
    ELIDED: ClassVar[str] = "…"
    # Fill of a cell by eighths, emptiest first: index `n` covers n/8 of the cell.
    EIGHTHS: ClassVar[str] = " ▏▎▍▌▋▊▉█"
    LEVELS: ClassVar[str] = "▁▂▃▄▅▆▇█"
    # Frames per second of a spinner.
    RATE: ClassVar[int] = 12

    @classmethod
    def spin(cls, seconds: float) -> str:
        """Return the spinner's frame at `seconds` on any monotonic clock."""
        return cls.SPINNER[int(seconds * cls.RATE) % len(cls.SPINNER)]
