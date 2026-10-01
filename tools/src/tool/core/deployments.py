"""The lease on the shared dev and fixture deployments.

A deploy rotates the wire contract under every hosted test running against them, so a deploy and
the hosted tests that must see it hold one `flock` (`dev.lock` in the budget directory) for as long
as they run; the kernel drops it when its holder exits, crashes or is killed.
"""

import contextlib
from dataclasses import dataclass
import os
from pathlib import Path
import sys
import time
from typing import TYPE_CHECKING, ClassVar
import zipfile

from tool.core.budget import COMMAND, Budget, Holder
from tool.core.error import RefusalError
from tool.core.lock import Lock
from tool.core.screen import Screen

if TYPE_CHECKING:
    from collections.abc import Iterator, Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

# Set in the environment of whatever runs under the lease, child `tool` processes included, so a
# step nested in a leased run (a landing's deploy, a bisect's lane) runs inside it.
LEASED = "CONVEX_EMBEDDED_DEV_LEASE"


@dataclass(frozen=True, slots=True)
class Deployments:
    path: Path
    # What a wipe clears: the app's own tables, and the embedded component's. Static hosting keeps
    # the uploaded demo, and the fixture's migrations component its state.
    COMPONENTS: ClassVar[tuple[str | None, ...]] = (None, "embedded")

    @classmethod
    def open(cls, env: Mapping[str, str]) -> Deployments:
        return cls(Budget.open(env).directory / "dev.lock")

    @staticmethod
    def local(shell: Shell) -> bool:
        """Whether this run's hosted tests target a lane's private local backend instead."""
        return shell.env.get("CONVEX_EMBEDDED_HOSTED") == "local"

    def held(self, shell: Shell) -> bool:
        return shell.env.get(LEASED) == str(self.path)

    @contextlib.contextmanager
    def hold(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold the lease while `what` runs; wait, naming the holder, while another has it."""
        if self.held(shell) or self.local(shell):
            yield shell
            return
        Budget.open(shell.env).ordered(shell.env, f"take the dev lease for {what}")
        lock = Lock.open(self.path, block=False)
        if lock is None:
            with shell.waiting(f"dev: {what} waits for {self.describe(shell)}"):
                lock = Lock.open(self.path)
        try:
            lock.write(
                {
                    "pid": os.getpid(),
                    "lane": shell.env.get("CONVEX_EMBEDDED_BUDGET_LANE") or shell.cwd.name,
                    "command": shell.env.get(COMMAND) or " ".join(sys.argv[1:]),
                    "what": what,
                    "since": time.time(),
                },
            )
            yield shell.with_env({LEASED: str(self.path)})
        finally:
            lock.close()

    def wipe(self, shell: Shell, workspace: Workspace, *, fixture: bool = True) -> None:
        """Clear every document of the dev deployment, and of the fixture unless told not to.

        An import of an empty snapshot with `--replace-all` empties each table the schema names
        and drops the rest. It is refused outside the lease: a run against a private local backend
        takes none, and the import goes to the deployment `.env.local` names, which is the shared
        one, under whatever run holds it.
        """
        if not self.held(shell):
            raise RefusalError(
                action="wipe the dev deployments",
                reason="this run does not hold the dev lease",
                fix="wipe through `tool dev wipe`, or a hosted run that takes the lease",
            )
        roots = [workspace.root, *([workspace.package / "tests/fixture"] if fixture else [])]
        with workspace.temporary("wipe-") as scratch:
            empty = Path(scratch) / "empty.zip"
            zipfile.ZipFile(empty, "w").close()
            for root in roots:
                for component in self.COMPONENTS:
                    scope = ("--component", component) if component else ()
                    shell.run(
                        workspace.vp,
                        "exec",
                        "convex",
                        "import",
                        "--replace-all",
                        "--yes",
                        *scope,
                        empty,
                        cwd=root,
                    )

    def holder(self, shell: Shell) -> Holder | None:
        """Return who holds the lease now, as the processes with it open confirm, or `None`."""
        fields = Lock.holder(self.path)
        if fields is None:
            return None
        owners = Lock.owners(shell, [self.path]).get(self.path.name, [])
        return Holder.decode(0, fields).verified(owners)

    def describe(self, shell: Shell) -> str:
        holder = self.holder(shell)
        if holder is None:
            return "a holder that just let go"
        held = Screen.span(time.time() - holder.since) if holder.since else "?"
        return f"{holder.lane} `{holder.command}` (pid {holder.pid}, held {held})"
