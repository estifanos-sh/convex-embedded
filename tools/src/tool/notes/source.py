from typing import TYPE_CHECKING, Protocol

if TYPE_CHECKING:
    from tool.notes.bump import Bump
    from tool.notes.entry import Entry


class Source(Protocol):
    """Where one kind of dependency's release notes are read."""

    def entry(self, bump: Bump) -> Entry: ...
