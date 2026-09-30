from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, ClassVar, Self

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Settings:
    """`pnpm-workspace.yaml`, read and edited line by line so its comments and order stay.

    Only flat top-level maps are edited (`catalog`, `patchedDependencies`): an entry is one
    two-space-indented `key: value` line, as pnpm writes them.
    """

    path: Path
    lines: list[str]

    NAME: ClassVar[str] = "pnpm-workspace.yaml"
    ENTRY: ClassVar[re.Pattern[str]] = re.compile(
        r'^  (?:"(?P<quoted>[^"]+)"|(?P<bare>[^:#\s"][^:]*?)):\s*(?P<value>[^#]*?)'
        r"(?P<comment>\s+#.*)?$",
    )

    @classmethod
    def open(cls, root: Path) -> Self:
        path = root / cls.NAME
        return cls(path, path.read_text().split("\n"))

    def write(self) -> None:
        self.path.write_text("\n".join(self.lines))

    def span(self, section: str) -> tuple[int, int] | None:
        """Return the lines of a top-level section, its header's index and its end's."""
        try:
            start = self.lines.index(f"{section}:")
        except ValueError:
            return None
        end = start + 1
        while end < len(self.lines) and not re.match(r"\S", self.lines[end]):
            end += 1
        while end > start + 1 and not self.lines[end - 1].strip():
            end -= 1
        return start, end

    def entries(self, section: str) -> dict[str, tuple[int, str]]:
        """Map each entry of `section` to its line and its value, unquoted."""
        span = self.span(section)
        if span is None:
            return {}
        found: dict[str, tuple[int, str]] = {}
        for index in range(span[0] + 1, span[1]):
            entry = self.ENTRY.match(self.lines[index])
            if entry is None:
                continue
            value = entry["value"].strip()
            if len(value) > 1 and value[0] == value[-1] and value[0] in "\"'":
                value = value[1:-1]
            if value:
                found[entry["quoted"] or entry["bare"]] = (index, value)
        return found

    @property
    def catalog(self) -> dict[str, str]:
        return {name: value for name, (_, value) in self.entries("catalog").items()}

    @property
    def patches(self) -> dict[str, str]:
        return {key: value for key, (_, value) in self.entries("patchedDependencies").items()}

    def assign(self, section: str, key: str, value: str) -> None:
        """Set `key` in `section`, keeping its line's comment; a new key ends the section."""
        entry = self.entries(section).get(key)
        if entry is not None:
            match = self.ENTRY.match(self.lines[entry[0]])
            comment = "" if match is None else match["comment"] or ""
            self.lines[entry[0]] = f"{self.line(key, value)}{comment}"
            return
        span = self.span(section)
        if span is None:
            while self.lines and not self.lines[-1].strip():
                self.lines.pop()
            self.lines.extend([f"{section}:", self.line(key, value), ""])
            return
        self.lines.insert(span[1], self.line(key, value))

    def remove(self, section: str, key: str) -> None:
        entry = self.entries(section).get(key)
        if entry is None:
            return
        del self.lines[entry[0]]
        span = self.span(section)
        if span is not None and span[1] == span[0] + 1:
            del self.lines[span[0]]

    @staticmethod
    def line(key: str, value: str) -> str:
        name = f'"{key}"' if key[:1] in "@!&*" else key
        text = f'"{value}"' if value[:1] in "@!&*{[" or value.endswith(":") else value
        return f"  {name}: {text}"
