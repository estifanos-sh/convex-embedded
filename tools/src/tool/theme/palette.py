from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Palette:
    """The named colours of one mode; every style `tool` draws is one of these tokens."""

    dark: bool
    background: str
    surface: str
    raised: str
    border: str
    muted: str
    subtle: str
    text: str
    strong: str
    violet: str
    pink: str
    teal: str
    ok: str
    fail: str
    warn: str
    # Chart series in their fixed order, one hue per subject, never cycled: checked for colour-blind
    # separation between neighbours and contrast against `background` in this mode.
    series: tuple[str, ...]
