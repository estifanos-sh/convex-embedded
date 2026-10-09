"""The lease on the shared dev deployment.

A deploy rotates the wire contract under everything running against it, so a deploy and a wipe
hold one `flock` (`~/.cache/convex-embedded/dev.lock`, shared by every checkout) for as long as
they run; the kernel drops it when its holder exits, crashes or is killed.
"""

import contextlib
from dataclasses import dataclass
import os
from pathlib import Path
import sys
import time
from typing import TYPE_CHECKING, ClassVar
import zipfile

from tool.core.error import RefusalError
from tool.core.holder import COMMAND, Holder
from tool.core.lock import Lock
from tool.core.screen import Screen

if TYPE_CHECKING:
    from collections.abc import Iterator, Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

# Set in the environment of whatever runs under the lease, child `tool` processes included, so a
# step nested in a leased run runs inside it.
LEASED = "CONVEX_EMBEDDED_DEV_LEASE"


@dataclass(frozen=True, slots=True)
class Deployments:
    path: Path
    # What a wipe clears: the app's own tables, and the embedded component's. Static hosting keeps
    # the uploaded demo.
    COMPONENTS: ClassVar[tuple[str | None, ...]] = (None, "embedded")

    @classmethod
    def open(cls, env: Mapping[str, str]) -> Deployments:
        cache = Path(env.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "convex-embedded"
        cache.mkdir(parents=True, exist_ok=True)
        return cls(cache / "dev.lock")

    def held(self, shell: Shell) -> bool:
        return shell.env.get(LEASED) == str(self.path)

    @contextlib.contextmanager
    def hold(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold the lease while `what` runs; wait, naming the holder, while another has it."""
        if self.held(shell):
            yield shell
            return
        lock = Lock.open(self.path, block=False)
        if lock is None:
            with shell.waiting(f"dev: {what} waits for {self.describe(shell)}"):
                lock = Lock.open(self.path)
        try:
            lock.write(
                {
                    "pid": os.getpid(),
                    "lane": shell.cwd.name,
                    "command": shell.env.get(COMMAND) or " ".join(sys.argv[1:]),
                    "what": what,
                    "since": time.time(),
                },
            )
            yield shell.with_env({LEASED: str(self.path)})
        finally:
            lock.close()

    def wipe(self, shell: Shell, workspace: Workspace) -> None:
        """Clear every document of the dev deployment.

        An import of an empty snapshot with `--replace-all` empties each table the schema names
        and drops the rest. It is refused outside the lease: the import goes to the deployment
        `.env.local` names, which is the shared one, under whatever run holds it.
        """
        if not self.held(shell):
            raise RefusalError(
                action="wipe the dev deployment",
                reason="this run does not hold the dev lease",
                fix="wipe through `tool dev wipe`",
            )
        with workspace.temporary("wipe-") as scratch:
            empty = Path(scratch) / "empty.zip"
            zipfile.ZipFile(empty, "w").close()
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
                    cwd=workspace.root,
                )

    def holder(self, shell: Shell) -> Holder | None:
        """Return who holds the lease now, as the processes with it open confirm, or `None`."""
        fields = Lock.holder(self.path)
        if fields is None:
            return None
        owners = Lock.owners(shell, [self.path]).get(self.path.name, [])
        return Holder.decode(fields).verified(owners)

    def describe(self, shell: Shell) -> str:
        holder = self.holder(shell)
        if holder is None:
            return "a holder that just let go"
        held = Screen.span(time.time() - holder.since) if holder.since else "?"
        return f"{holder.lane} `{holder.command}` (pid {holder.pid}, held {held})"
