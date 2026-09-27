from dataclasses import dataclass, field

# A cell's text and the name of its style in `Screen.STYLES` ("" for none).
type Cell = tuple[str, str]


@dataclass(frozen=True, slots=True)
class Table:
    """Rows of styled cells: a rich table on a terminal, aligned plain text elsewhere."""

    columns: tuple[str, ...]
    rows: tuple[tuple[Cell, ...], ...]
    title: str = ""
    caption: str = ""
    # Indexes of the columns aligned right (numbers).
    right: frozenset[int] = field(default_factory=frozenset)
    # The one column that gives way on a narrow terminal, cut with an ellipsis rather than wrapped
    # (a command line, a function name); plain text keeps it whole.
    wide: int | None = None

    def plain(self) -> str:
        lines = [self.title] if self.title else []
        texts = [tuple(text for text, _ in row) for row in self.rows]
        header = [self.columns] if any(self.columns) else []
        widths = [
            max(len(row[index]) for row in [*header, *texts]) for index in range(len(self.columns))
        ]
        for row in [*header, *texts]:
            cells = [
                text.rjust(width) if index in self.right else text.ljust(width)
                for index, (text, width) in enumerate(zip(row, widths, strict=True))
            ]
            lines.append("  ".join(cells).rstrip())
        if self.caption:
            lines.append(self.caption)
        return "\n".join(lines)
