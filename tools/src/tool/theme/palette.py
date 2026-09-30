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
