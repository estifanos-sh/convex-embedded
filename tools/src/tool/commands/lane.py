import argparse
import os
import shutil
from pathlib import Path

from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

SKIP = {"node_modules", ".jj", ".git", "target", "dist", ".venv"}


def env_files(root: Path) -> list[Path]:
    """Every untracked `.env.local` in the checkout, relative to its root."""
    found: list[Path] = []
    for directory, subdirectories, files in os.walk(root):
        subdirectories[:] = [name for name in subdirectories if name not in SKIP]
        if ".env.local" in files:
            found.append((Path(directory) / ".env.local").relative_to(root))
    return sorted(found)


def lanes_home(workspace: Workspace) -> Path:
    configured = workspace.value("CONVEX_EMBEDDED_LANES")
    return Path(configured) if configured else Path.home() / "dev/.rifts/convex-embedded"


def new(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    """A jj workspace for a lane, ready to build: its env files, its install, its own change."""
    path: Path = args.path or lanes_home(workspace) / f"w-{args.name}"
    if path.exists():
        raise Failure(f"{path} already exists")
    shell.run("jj", "workspace", "add", "--name", args.name, path, "-r", args.base)
    for relative in env_files(workspace.root):
        (path / relative).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(workspace.root / relative, path / relative)
        shell.say(f"copied {relative}")
    lane = shell.at(path)
    lane.run("pnpm", "install", "--offline")
    # `workspace add` already gave the lane a fresh change of its own on the base; naming it is
    # what `jj new -m` would do without stacking a second empty change.
    lane.run("jj", "describe", "-m", f"rift: {args.name}")
    shell.say(f"lane {args.name} ready at {path}")


def register(commands: Commands) -> None:
    parser = command(commands, "lane", "Manage lane workspaces.", lambda *_: None)
    lanes = parser.add_subparsers(dest="action", required=True, metavar="<action>")
    create = lanes.add_parser(
        "new",
        help="A jj workspace from a base, with this checkout's .env.local files, installed, on its "
        "own `rift: <name>` change.",
    )
    create.set_defaults(run=new)
    create.add_argument("name")
    create.add_argument(
        "--base", default="@", help="the revision the lane starts from (default: @)"
    )
    create.add_argument(
        "--path",
        type=Path,
        help="where it goes (default: $CONVEX_EMBEDDED_LANES or ~/dev/.rifts/convex-embedded, then w-<name>)",
    )
