from dataclasses import dataclass
import shutil
from typing import TYPE_CHECKING

from tool.commands.build import Build
from tool.commands.lane import Lane
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from tool.core.output import Output
    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Checkout:
    """A scratch jj workspace that is moved from revision to revision, never a lane's own work.

    `tool dev deploy` and `tool bisect` build and run what a revision holds there, so the
    integration checkout and the lanes keep their working copies. Its working copy is a fresh
    change on the revision each time: what a deploy regenerates there is abandoned with it.
    """

    workspace: Workspace
    shell: Shell
    output: Output

    def at(self, name: str, revision: str) -> tuple[Workspace, Shell]:
        """Put workspace `name` on a fresh change on `revision`, installed and with `dist` built."""
        lane = Lane(self.workspace, self.shell, self.output)
        path = (lane.home / f"w-{name}").resolve()
        commit = self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "-r",
            revision,
            "-T",
            "commit_id",
        ).strip()
        if not path.exists():
            self.shell.run("jj", "workspace", "add", "--name", name, path, "-r", commit)
            for relative in lane.env_files():
                (path / relative).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(self.workspace.root / relative, path / relative)
        there = self.shell.at(path)
        there.run("jj", "workspace", "update-stale", check=False)
        before = there.read("jj", "log", "--no-graph", "-r", "@", "-T", "commit_id").strip()
        there.run("jj", "new", "--quiet", commit)
        # The previous working copy was scratch: what a deploy or a build regenerated there.
        there.run("jj", "abandon", "--quiet", f"present({before}) ~ ::@", check=False)
        there.run("pnpm", "install", "--offline")
        checkout = Workspace(path)
        Build(checkout, there, self.output).ts()
        return checkout, there
