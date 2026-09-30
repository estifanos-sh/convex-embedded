from dataclasses import dataclass

from tool.theme.glyph import Glyph


@dataclass(slots=True)
class Kind:
    """Lines of one shape: their words where every member agrees, how many, and the last seen."""

    words: list[str | None]
    count: int = 1
    last: int = 0

    def add(self, words: list[str], index: int) -> None:
        for position, word in enumerate(words):
            if self.words[position] != word:
                self.words[position] = None
        self.count += 1
        self.last = index

    @property
    def text(self) -> str:
        shown: list[str] = []
        for word in self.words:
            if word is None:
                if not shown or shown[-1] != Glyph.ELIDED:
                    shown.append(Glyph.ELIDED)
            else:
                shown.append(word)
        line = " ".join(shown)
        return line if self.count == 1 else f"{Glyph.TIMES}{self.count} {line}"
