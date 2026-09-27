import os
from typing import TYPE_CHECKING, ClassVar

import pytest

from tool.core.command import Command
from tool.core.commands import Commands
from tool.core.session import Session
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


class Reader(Command):
    name = "reader"
    seen: ClassVar[list[str | None]] = []

    def run(self) -> None:
        Reader.seen.append(self.shell.env.get(Tree.HELD))


class Query(Reader):
    name = "query"
    reads: ClassVar[bool] = False


@pytest.mark.parametrize(("command", "mode"), [(Reader, "read"), (Query, None)])
def test_a_command_that_reads_the_tree_runs_holding_it_shared(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    command: type[Command],
    mode: str | None,
) -> None:
    monkeypatch.setattr(Workspace, "open", classmethod(lambda _: Workspace(tmp_path)))
    monkeypatch.setattr(os, "environ", {k: v for k, v in os.environ.items() if k != Tree.HELD})
    Reader.seen.clear()

    Session([command.name]).run(command, "run", {}, ())

    tree = Tree.open(Workspace(tmp_path)).path
    assert Reader.seen == [None if mode is None else f"{mode}:{tree}"]


@pytest.mark.parametrize("name", ["validate", "mutants", "budget"])
def test_validate_mutants_and_budget_take_the_tree_themselves_or_not_at_all(name: str) -> None:
    assert not Commands.load(name).reads
