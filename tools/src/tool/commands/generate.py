from typing import TYPE_CHECKING, override

from tool.contract.contract import Contract
from tool.core.command import Command
from tool.core.dist import Dist

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.shell import Shell


class Generate(Command):
    name = "generate"
    summary = (
        "Regenerate contracts and the component API, rebuild dist, and nudge a running convex dev."
    )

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
        shell.run(
            workspace.bin("convex"),
            "codegen",
            "--component-dir",
            "packages/embedded/src/component",
            "--typecheck",
            "disable",
        )
        # `build:ts` is `vp pack` as a cached Vite Task, so an unchanged package skips the rebuild.
        shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)
        # `convex dev` resolves the component through `dist/` and rebundles only when its config
        # changes, so a running one picks the rebuild up from this touch.
        (workspace.root / "demos/app/convex/convex.config.ts").touch()
