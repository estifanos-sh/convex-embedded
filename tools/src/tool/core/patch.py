import json
from typing import TYPE_CHECKING, ClassVar

from tool.commands.lane import Lane
from tool.commands.stack import Stack

if TYPE_CHECKING:
    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Patch:
    """This checkout's change: what `validate --changed` selects its gates from."""

    FORK: ClassVar[str] = "heads(::@ & ::default@)"

    def __init__(self, workspace: Workspace, shell: Shell, output: Output) -> None:
        self.workspace = workspace
        self.shell = shell
        self.output = output

    def paths(self) -> list[str]:
        """Return the paths the change touches."""
        return self.shell.read("jj", "diff", "--name-only", *self.range()).split()

    def range(self) -> tuple[str, ...]:
        """Return the `jj diff` range of this checkout's change.

        A lane's change is every commit above the base `tool lane` created it on, however much
        unlanded work that base carries. Without one it is everything since the lane forked from
        the integration checkout; there, it is the working copy.
        """
        start = self.base() or self.one(self.FORK)
        return () if start == self.one("@") else ("--from", self.landed(start))

    def base(self) -> str | None:
        """Return the commit this lane was created on, while it is still below the lane."""
        names = self.shell.read("jj", "log", "--no-graph", "-r", "@", "-T", "working_copies")
        lanes = [name.removesuffix("@") for name in names.split() if name != "default@"]
        if not lanes:
            return None
        bookmark = Lane.bookmark(lanes[0])
        named = f'present(bookmarks(exact:"{bookmark}"))'
        if not self.one(named):
            self.output.warning(
                f"no {bookmark} records this lane's base (it was abandoned, or the lane predates "
                "it); the change is everything since the fork with default@",
            )
            return None
        below = self.one(f"({named}) & ::@")
        if not below:
            self.output.warning(
                f"{bookmark} is no longer below @; the change is everything since the fork with "
                "default@",
            )
            return None
        return below

    def landed(self, fork: str) -> str:
        """Return the lane's last commit that the integration checkout already holds.

        `tool stack` copies a commit another workspace builds on, so a lane started on work that
        has since landed still sits on the original, and its fork with the integration checkout
        is below that work; a diff from there would count the landed work as the lane's. A lane
        commit holds when a commit landed since the fork has its description and patch, as
        `tool stack` recognises its own copies.
        """
        stack = Stack(self.workspace, self.shell, self.output)
        since: dict[str, list[str]] = {}
        for line in self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "-r",
            f"{fork}..default@",
            "-T",
            'commit_id ++ " " ++ json(description) ++ "\\n"',
        ).splitlines():
            commit, text = line.split(" ", 1)
            since.setdefault(json.loads(text), []).append(commit)
        for commit in self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "--reversed",
            "-r",
            f"({fork}::@) ~ {fork}",
            "-T",
            'commit_id ++ "\\n"',
        ).split():
            patch = stack.patch(commit)
            if not any(
                stack.patch(copy) == patch for copy in since.get(stack.description(commit), [])
            ):
                break
            fork = commit
        return fork

    def one(self, revset: str) -> str:
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", "commit_id").strip()
