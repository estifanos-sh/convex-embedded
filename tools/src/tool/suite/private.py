import contextlib
import os
from typing import TYPE_CHECKING, ClassVar

from tool.commands.demo import Demo
from tool.core.backend import Backend
from tool.core.dist import Dist
from tool.core.outcome import Outcome
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from collections.abc import Iterator

    from tool.core.output import Output
    from tool.core.report import Body
    from tool.core.shell import Env, Shell
    from tool.core.workspace import Workspace


class Private:
    """The hosted lanes, each against a private local backend of its own, deployed from the tree.

    Each lane's vitest projects run over the builds the graph made, its deployment named in their
    environment: no dev lease, no shared deployment, and the lanes run beside each other.
    """

    # The app each lane's backend deploys, from the checkout's root.
    APPS: ClassVar[dict[str, str]] = {
        "remote": "packages/embedded/tests/fixture",
        "demo": ".",
        "browser": ".",
    }
    # What each lane needs built first, as graph steps.
    NEEDS: ClassVar[dict[str, tuple[str, ...]]] = {
        "remote": ("native",),
        "demo": ("dist", "wasm"),
        "browser": ("dist", "wasm", "wasm-testkit"),
    }
    # The vitest projects each lane runs.
    PROJECTS: ClassVar[dict[str, tuple[str, ...]]] = {
        "remote": ("remote",),
        "demo": ("demo",),
        "browser": ("browser", "webkit"),
    }

    def __init__(self, workspace: Workspace, shell: Shell, output: Output) -> None:
        self.workspace = workspace
        self.shell = shell
        self.output = output

    @contextlib.contextmanager
    def bodies(
        self,
        lanes: set[str],
        filters: tuple[str, ...] = (),
    ) -> Iterator[dict[str, Body]]:
        """Start a backend for each of `lanes` this runs, and yield their steps; stop them after."""
        with contextlib.ExitStack() as held:
            bodies: dict[str, Body] = {}
            for lane in sorted(lanes & self.APPS.keys()):
                backend = held.enter_context(
                    Backend.open(
                        self.workspace,
                        self.shell,
                        f"{lane}-{os.getpid()}",
                        (self.workspace.root / self.APPS[lane]).resolve(),
                    ),
                )
                bodies[lane] = self.body(lane, backend, filters)
            yield bodies

    def body(self, lane: str, backend: Backend, filters: tuple[str, ...] = ()) -> Body:
        """Run `lane`'s projects against `backend`; with `filters`, only the tests they match.

        A narrowed project that matches nothing passes over, as long as one project ran a test.
        """
        env: Env = {
            "CONVEX_EMBEDDED_HOSTED": "local",
            "VITE_CONVEX_URL": backend.url,
            "CONVEX_URL": backend.url,
        }
        if lane == "remote":
            env |= {
                "CONVEX_EMBEDDED_FIXTURE_URL": backend.url,
                "CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY": backend.key,
            }

        def run(shell: Shell) -> Outcome:
            with Dist.open(self.workspace).read(shell.with_env(env), lane) as reading:
                # The demo's bundle names its deployment, so it is built for this backend.
                if lane == "demo":
                    Demo(self.workspace, reading, self.output).bundle()
                narrowed = (*filters, "--passWithNoTests") if filters else ()
                outcome = Outcome()
                ran = 0
                for project in self.PROJECTS[lane]:
                    tally = Vitest(self.workspace, reading).run(project, *narrowed, env=env)
                    self.output.tally(project, tally)
                    if filters and tally is not None and tally.executed == 0:
                        continue
                    ran += 1
                    outcome += Vitest.evidenced(project, tally, skips=bool(filters))
                if not ran:
                    return Outcome(problems=(f"No {lane} test matches {' '.join(filters)}.",))
                return outcome

        return run
