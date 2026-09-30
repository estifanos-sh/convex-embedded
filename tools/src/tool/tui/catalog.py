from typing import TYPE_CHECKING

from textual.fuzzy import Matcher

from tool.core.commands import Commands
from tool.core.session import Session
from tool.tui.entry import Entry
from tool.tui.form import Form

if TYPE_CHECKING:
    from typer._click import Command as Click


class Catalog:
    """Every registered command, in the help's groups and order, read from the tree Typer builds."""

    def __init__(self, commands: Commands | None = None) -> None:
        commands = commands or Commands()
        root = commands.tree(Session([]))
        subcommands: dict[str, Click] = getattr(root, "commands", {})
        entries = []
        for name in commands.COMMANDS:
            command = commands.load(name)
            click = subcommands[name]
            nested: dict[str, Click] = getattr(click, "commands", {})
            verbs = tuple(nested.items()) if command.verbs else (("", click),)
            entries.append(
                Entry(
                    name=name,
                    panel=command.panel,
                    summary=command.summary,
                    passthrough=command.passthrough,
                    verbs=verbs,
                    examples=command.examples,
                ),
            )
        self.entries = tuple(entries)

    @property
    def panels(self) -> tuple[str, ...]:
        return tuple(dict.fromkeys(entry.panel for entry in self.entries))

    def search(self, query: str) -> list[Entry]:
        """Return the entries `query` matches, best first; every entry, in order, for no query."""
        if not query.strip():
            return list(self.entries)
        matcher = Matcher(query)
        scored = [
            (max(matcher.match(entry.name) * 2, matcher.match(entry.summary)), index, entry)
            for index, entry in enumerate(self.entries)
        ]
        return [entry for score, _, entry in sorted(scored, key=lambda s: (-s[0], s[1])) if score]

    @staticmethod
    def form(entry: Entry, verb: str) -> Form:
        command = dict(entry.verbs)[verb]
        path = (entry.name, verb) if verb else (entry.name,)
        return Form(path, command, passthrough=entry.passthrough)
