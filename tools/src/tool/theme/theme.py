from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

from textual.theme import Theme as Textual

from tool.theme.gradient import Gradient
from tool.theme.palette import Palette

if TYPE_CHECKING:
    from collections.abc import Mapping


@dataclass(frozen=True, slots=True)
class Theme:
    """One palette and everything derived from it.

    That is the Rich styles of the command line, the TUI's Textual theme, and the gradients that
    bars and headers are drawn along.
    """

    palette: Palette

    DARK: ClassVar[Palette] = Palette(
        dark=True,
        background="#17151f",
        surface="#1f1c2a",
        raised="#2a2638",
        border="#3b3650",
        muted="#6f6a85",
        subtle="#a39fb8",
        text="#e6e2f0",
        strong="#fbf9ff",
        violet="#8b7bff",
        pink="#ff6ad5",
        teal="#3fe0c5",
        ok="#4ade9a",
        fail="#ff5f87",
        warn="#f7c46c",
        series=("#8b7bff", "#14a891", "#d0742f", "#3d8fe0", "#e055b8", "#86a030"),
    )
    LIGHT: ClassVar[Palette] = Palette(
        dark=False,
        background="#fbfaf7",
        surface="#f3f1ee",
        raised="#e8e4f0",
        border="#d6d1e2",
        muted="#948fa6",
        subtle="#67627c",
        text="#2b2838",
        strong="#15121f",
        violet="#5a43e6",
        pink="#d0339c",
        teal="#0d9c88",
        ok="#15945d",
        fail="#d33562",
        warn="#ad7612",
        series=("#5a43e6", "#0d9c88", "#c0601c", "#2f74c8", "#d0339c", "#6f8a1e"),
    )
    # `TOOL_THEME` picks the mode; dark is the default.
    VARIABLE: ClassVar[str] = "TOOL_THEME"

    @classmethod
    def open(cls, env: Mapping[str, str]) -> Theme:
        return cls(cls.LIGHT if env.get(cls.VARIABLE, "").lower() == "light" else cls.DARK)

    @property
    def name(self) -> str:
        return "tool-dark" if self.palette.dark else "tool-light"

    @property
    def styles(self) -> dict[str, str]:
        """Return the Rich style of each name a `Cell` may carry."""
        p = self.palette
        return {
            "ok": p.ok,
            "best": f"bold {p.ok}",
            "fail": f"bold {p.fail}",
            "hit": p.teal,
            "skip": p.muted,
            "wait": p.warn,
            "run": p.violet,
            "warn": p.warn,
            "dim": p.muted,
            "muted": p.muted,
            "subtle": p.subtle,
            "bold": f"bold {p.strong}",
            "head": f"bold {p.violet}",
            "change": p.teal,
            "label": p.strong,
            "key": p.muted,
            "value": p.text,
            "accent": p.violet,
            "pink": p.pink,
            "teal": p.teal,
            "rule": p.border,
            "fix": p.teal,
            "chosen": f"bold {p.violet}",
            "cursor": f"bold {p.pink}",
        }

    @property
    def accent(self) -> Gradient:
        """The gradient headers and progress run along: violet into pink."""
        return Gradient((self.palette.violet, self.palette.pink))

    @property
    def cool(self) -> Gradient:
        """The gradient charts run along: teal into violet."""
        return Gradient((self.palette.teal, self.palette.violet))

    @property
    def textual(self) -> Textual:
        p = self.palette
        return Textual(
            name=self.name,
            primary=p.violet,
            secondary=p.pink,
            accent=p.teal,
            foreground=p.text,
            background=p.background,
            surface=p.surface,
            panel=p.raised,
            success=p.ok,
            warning=p.warn,
            error=p.fail,
            dark=p.dark,
            variables={
                "border": p.border,
                "border-blurred": p.border,
                "text-muted": p.muted,
                "text-subtle": p.subtle,
                "text-strong": p.strong,
                "violet": p.violet,
                "pink": p.pink,
                "teal": p.teal,
                "raised": p.raised,
                "footer-key-foreground": p.pink,
                "footer-description-foreground": p.muted,
                "footer-background": p.background,
                "input-cursor-background": p.pink,
                "input-selection-background": f"{p.violet} 35%",
                "block-cursor-background": p.raised,
                "block-cursor-foreground": p.strong,
                "block-cursor-text-style": "bold",
                "scrollbar": p.raised,
                "scrollbar-hover": p.border,
                "scrollbar-active": p.violet,
            },
        )
