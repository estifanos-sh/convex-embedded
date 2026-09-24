import argparse

from tool.commands.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

DEAD_CODE = (
    ("--unused-files", "--unused-exports", "--unused-types", "--boundary-violations"),
    ("--unused-files", "--unused-exports", "--production"),
    (
        "--unused-exports",
        "--include-entry-exports",
        "--production",
        "--type-aware",
        "--file",
        "demos/app/convex/embedded.generated.ts",
    ),
)


def contract(workspace: Workspace, shell: Shell) -> None:
    [generated] = Contract.open(workspace, shell)
    generated.check(workspace)


def dead(workspace: Workspace, shell: Shell) -> None:
    for flags in DEAD_CODE:
        shell.run(workspace.vp, "exec", "fallow", "dead-code", *flags, "--fail-on-issues")


def clippy(workspace: Workspace, shell: Shell) -> None:
    with Budget.open(shell.env).jobserver.acquire(shell, "clippy") as built:
        for features in (("--all-features",), ()):
            built.run(
                "cargo",
                "clippy",
                "--workspace",
                "--all-targets",
                *features,
                "--locked",
                "--",
                "-D",
                "warnings",
            )


def fmt(workspace: Workspace, shell: Shell) -> None:
    shell.run("cargo", "fmt", "--check")


def vp(workspace: Workspace, shell: Shell) -> None:
    shell.run(workspace.vp, "check")


def shape(workspace: Workspace, shell: Shell) -> None:
    shell.run(workspace.vp, "run", "shape")


def python(workspace: Workspace, shell: Shell) -> None:
    shell.run("uv", "run", "ruff", "format", "--check", "tools")
    shell.run("uv", "run", "ruff", "check", "tools")
    shell.run("uv", "run", "ty", "check", "tools")
    shell.run("uv", "run", "pytest", "-q", "tools/tests")


STEPS = {
    "contract": contract,
    "fmt": fmt,
    "vp": vp,
    "shape": shape,
    "python": python,
    "dead": dead,
    "clippy": clippy,
}


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    unknown = set(args.only) - STEPS.keys()
    if unknown:
        raise Failure(f"unknown gates {sorted(unknown)}; choose from {list(STEPS)}")
    for name in args.only or STEPS:
        STEPS[name](workspace, shell)


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "check",
        "Static gates: generated contracts, rustfmt, vp check, shape rules (ast-grep), "
        "the Python tooling (ruff, ty, pytest), dead code (fallow), clippy.",
        _run,
    )
    parser.add_argument("only", nargs="*", help=f"run only these gates: {', '.join(STEPS)}")
