import argparse
import re
import shutil
import tempfile
from pathlib import Path

from tool.commands import mutants
from tool.core.budget import Budget
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

RELEASE_GATES = ("engine_bench", "merge_author_bench", "remote_page_bench")


def affected(workspace: Workspace, shell: Shell) -> str | None:
    """A nextest filter over the crates the working-copy change touches and their dependents."""
    crates: set[str] = set()
    patch = mutants.change(workspace, shell).read_text()
    # cargo-fuzz keeps `crates/fuzz` out of the workspace, so nextest cannot name it.
    members = set(re.findall(r'"crates/([^"]+)"', (workspace.root / "Cargo.toml").read_text()))
    for path in re.findall(r"^diff --git a/\S+ b/(\S+)$", patch, re.M):
        if (match := re.match(r"^crates/([^/]+)/", path)) and match.group(1) in members:
            manifest = (workspace.root / "crates" / match.group(1) / "Cargo.toml").read_text()
            if name := re.search(r'^name\s*=\s*"([^"]+)"', manifest, re.M):
                crates.add(name.group(1))
                continue
        # turso_core is excluded from the workspace, so nextest can only name what depends on it.
        if path.startswith("vendor/turso-core/"):
            crates.add("storage")
        elif path.startswith("protocol/merge/"):
            crates |= {"merge", "storage"}
        elif path in {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"}:
            return "all()"
    return " | ".join(f"rdeps({crate})" for crate in sorted(crates)) or None


def nextest(workspace: Workspace, shell: Shell, *args: str) -> int:
    return shell.run(
        "cargo", "nextest", "run", "--workspace", "--all-features", "--locked", *args, check=False
    )


def hygiene(workspace: Workspace, shell: Shell, selection: list[str]) -> None:
    """Runs tests under a private TMPDIR and fails if they leave anything in it."""
    selection = selection or ["-p", "storage", "--all-features"]
    # The build runs under the usual TMPDIR first: the compiler's own temporaries are not the tests'.
    shell.run("cargo", "nextest", "run", "--no-run", *selection)
    root = Path(tempfile.mkdtemp(prefix="convex-embedded-hygiene-"))
    try:
        code = shell.run(
            "cargo",
            "nextest",
            "run",
            "--no-fail-fast",
            *selection,
            env={"TMPDIR": str(root)},
            check=False,
        )
        left = sorted(entry.name for entry in root.iterdir())
    finally:
        shutil.rmtree(root, ignore_errors=True)
    if left:
        listed = "\n".join(left[:20])
        raise Failure(f"tests left {len(left)} entries in TMPDIR:\n{listed}")
    shell.say("tests left no entries in TMPDIR")
    if code != 0:
        raise Failure("tests failed")


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    with (
        Budget.open(shell.env).acquire(shell, f"rust {args.scope}") as leased,
        Budget.open(leased.env).jobserver.acquire(leased) as built,
    ):
        _scope(args.scope, args.args, workspace, built)


def _scope(scope: str, extra: list[str], workspace: Workspace, shell: Shell) -> None:
    match scope:
        case "all":
            code = nextest(workspace, shell, *extra)
        case "affected":
            selected = affected(workspace, shell)
            if selected is None:
                shell.say("No Rust crate changed in the working-copy change.")
                return
            shell.say(f"nextest filter: {selected}")
            code = nextest(workspace, shell, "-E", selected, *extra)
        case "release":
            gates = [arg for gate in RELEASE_GATES for arg in ("--test", gate)]
            code = shell.run(
                "cargo",
                "test",
                "--release",
                "--workspace",
                "--all-features",
                "--locked",
                *gates,
                *extra,
                check=False,
            )
        case _:
            hygiene(workspace, shell, extra)
            return
    if code != 0:
        raise Failure(f"cargo exited {code}")


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "rust",
        "Rust tests: the workspace under nextest (all), only the crates the change touches and "
        "their dependents (affected), the release-profile cost gates (release), or a run that must "
        "leave TMPDIR empty (hygiene). Trailing arguments go to nextest.",
        _run,
    )
    parser.add_argument(
        "scope", nargs="?", default="all", choices=["all", "affected", "release", "hygiene"]
    )
    parser.set_defaults(passthrough=True)
