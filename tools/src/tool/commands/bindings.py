import argparse

from tool.commands.contract import Contract
from tool.core.command import Commands, command
from tool.core.shell import Shell
from tool.core.workspace import Workspace


def bindings(workspace: Workspace, shell: Shell) -> None:
    """Regenerates the contracts and the component API, then rebuilds `dist`."""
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


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    bindings(workspace, shell)


def register(commands: Commands) -> None:
    command(
        commands,
        "bindings",
        "Regenerate contracts and the component API, rebuild dist, and nudge a running convex dev.",
        _run,
    )
