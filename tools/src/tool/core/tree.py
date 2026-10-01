"""The checkout's source tree, which an in-place cargo-mutants pass rewrites.

A pass that scores in place writes each mutant into the checkout's own sources, so a build, test
run or check reading them meanwhile reads a mutant. The pass takes `tree.lock` exclusively, and
every command and `validate` step that reads the tree takes it shared: a standalone `tool mutants`
and any other `tool` run in one checkout never overlap. Lock order is the tree, then the dev lease,
then `dist`, then the budget (`Budget.ordered` refuses a lock or lease taken under slots or a
token), so a pass waiting on readers never holds slots they wait for.
"""

from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

from tool.core.hold import Hold

if TYPE_CHECKING:
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Tree(Hold):
    HELD: ClassVar[str] = "CONVEX_EMBEDDED_TREE"

    @classmethod
    def open(cls, workspace: Workspace) -> Tree:
        return cls(
            workspace.scratch / "tree.lock",
            workspace.scratch / "tree-gate.lock",
            cls.HELD,
            "the steps reading it",
            "a mutants pass rewriting it",
        )
