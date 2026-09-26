from typing import TYPE_CHECKING, override

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.lock import Lock

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.shell import Shell


class Generate(Command):
    name = "generate"
    summary = (
        "Regenerate contracts and the component API, rebuild dist, and nudge a running convex dev."
    )

    LOCAL = "anonymous:anonymous-embedded"

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None: ...

    @override
    def run(self, args: Namespace) -> None:
        self.write()

    def write(self) -> None:
        """Regenerate the contracts and the component API, then rebuild `dist`."""
        with Dist.open(self.workspace).write(self.shell, "generate") as shell:
            self.rewrite(shell)

    def rewrite(self, shell: Shell) -> None:
        workspace = self.workspace
        [generated] = Contract.open(workspace, shell)
        generated.write(workspace, shell)
        # Component codegen pushes a synthetic app to a deployment for analysis. It goes to the
        # package's local anonymous backend, never the shared cloud deployment (whose pushes every
        # lane would otherwise touch); lanes share that one backend, so they take it in turn.
        lock = Lock.open(Budget.open(shell.env).directory / "codegen.lock")
        try:
            shell.run(
                workspace.bin("convex"),
                "codegen",
                "--component-dir",
                "src/component",
                "--typecheck",
                "disable",
                cwd=workspace.package,
                env={"CONVEX_DEPLOYMENT": self.LOCAL},
            )
        finally:
            lock.close()
        # `build:ts` is `vp pack` as a cached Vite Task, so an unchanged package skips the rebuild.
        shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)
        # `convex dev` resolves the component through `dist/` and rebundles only when its config
        # changes, so a running one picks the rebuild up from this touch.
        (workspace.root / "demos/app/convex/convex.config.ts").touch()
