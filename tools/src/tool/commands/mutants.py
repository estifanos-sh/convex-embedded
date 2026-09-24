import argparse
import json
import re
from pathlib import Path

from tool.core.budget import Budget, Lease
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

# cargo-mutants exits 2 when a mutant survived and 3 when the only failures were timeouts.
SURVIVED = 2
TIMED_OUT = 3


def change(workspace: Workspace, shell: Shell) -> Path:
    """The working-copy change as `target/change.diff`, which affected tests and mutants read."""
    path = workspace.root / "target/change.diff"
    path.parent.mkdir(exist_ok=True)
    path.write_text(shell.read("jj", "diff", "--git"))
    return path


def score(
    workspace: Workspace, shell: Shell, scope: list[str], extra: list[str], whole: bool = False
) -> None:
    """Scores `scope`, assuming its tests are green: `tool verify` runs them first."""
    budget = Budget.open(shell.env)
    with (
        budget.acquire(shell, "mutants", whole=whole) as leased,
        budget.jobserver.acquire(leased, "mutants") as built,
    ):
        _score(workspace, built, scope, extra)


def _score(workspace: Workspace, shell: Shell, scope: list[str], extra: list[str]) -> None:
    mutants = shell.with_env(
        {
            "NEXTEST_PROFILE": "mutants",
            # sccache refuses CARGO_INCREMENTAL, but `build.incremental` reaches only workspace
            # crates, so dependencies still come from the cache and a mutant rebuilds in seconds.
            "CARGO_BUILD_INCREMENTAL": "true",
        }
    )
    # With nothing to mutate in a diff, cargo-mutants prints no JSON at all rather than `[]`.
    listed = mutants.read("cargo", "mutants", "--list", "--json", *scope).strip()
    count = len(json.loads(listed)) if listed else 0
    if count == 0:
        shell.say("No mutants in scope.")
        return
    # A tree copy builds merge and storage cold, about what six incremental mutant builds in the
    # warm checkout cost: a small change is scored in place, a larger one across copies of three
    # of the lease's cores each, so the test phase does not starve the builds. Every copy's cargo
    # draws its build jobs from the jobserver; the lease bounds the copies' test threads.
    lease = Lease.decode(shell.env)
    cores = lease.cores if lease else 1
    copies = max(1, cores // 3)
    placement = ["--in-place"] if count <= copies else ["--jobs", str(copies)]
    mutants = mutants.with_env({"NEXTEST_TEST_THREADS": str(max(1, cores // copies))})
    shell.say(f"{count} mutants, {'in place' if count <= copies else f'{copies} copies'}")

    def run(*judge: str) -> int:
        return mutants.run(
            "cargo",
            "mutants",
            *placement,
            "--baseline",
            "skip",
            "--timeout",
            "120",
            "--build-timeout",
            "600",
            "--output",
            "target",
            *judge,
            *extra,
            *scope,
            check=False,
        )

    # A mutant is judged by its own crate's tests first, so a merge mutant rebuilds only merge;
    # the few that survive are judged again with storage, whose corpus exercises merge's admission.
    status = run()
    if status == SURVIVED:
        missed = (workspace.root / "target/mutants.out/missed.txt").read_text().split()
        status = run(
            "--test-package",
            "merge",
            "--test-package",
            "storage",
            *[arg for name in missed for arg in ("--re", f"^{re.escape(name)}$")],
        )
    # A mutant that runs the suite past the timeout (an unbounded loop) was detected, not missed.
    if status == TIMED_OUT:
        shell.say("Every surviving mutant timed out; see target/mutants.out/timeout.txt.")
        status = 0
    if status != 0:
        raise Failure(f"cargo mutants exited {status}; see target/mutants.out/missed.txt")


def diff(workspace: Workspace, shell: Shell, extra: list[str] | None = None) -> None:
    patch = change(workspace, shell)
    if not re.search(r"^diff --git a/crates/\S+\.rs ", patch.read_text(), re.M):
        shell.say("No Rust source changed in the working-copy change.")
        return
    score(workspace, shell, ["--in-diff", str(patch)], extra or [])


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    if args.file:
        files = [arg for file in args.file for arg in ("-f", file)]
        score(workspace, shell, files, args.args, whole=True)
    else:
        diff(workspace, shell, args.args)


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "mutants",
        "cargo-mutants over the working-copy change (`jj diff`, written to target/change.diff), or "
        "whole files with --file, each mutant judged by its own crate's tests and survivors again "
        "by merge and storage together. Assumes green tests (the baseline is skipped). Trailing "
        "arguments go to cargo-mutants.",
        _run,
    )
    parser.add_argument("--file", action="append", help="score this file instead of the diff")
    parser.set_defaults(passthrough=True)
