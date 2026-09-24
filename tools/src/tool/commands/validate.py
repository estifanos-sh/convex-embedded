import argparse
import json
import sys
import tempfile
import time
from collections.abc import Callable
from pathlib import Path

from tool.commands import bindings, build, check, mutants, rust, test
from tool.core.budget import Budget
from tool.core.command import Commands, command
from tool.core.report import Outcome, Report, Tally
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

type Body = Callable[[Workspace, Shell], Outcome | None]

LANES = ("unit", "storage", "server", "surface", "runtime", "remote", "demo-unit")


def _deploy(workspace: Workspace, shell: Shell) -> None:
    shell.run(workspace.vp, "exec", "convex", "dev", "--once")
    shell.run(
        workspace.vp, "exec", "convex", "dev", "--once", cwd=workspace.package / "tests/fixture"
    )


def _native(workspace: Workspace, shell: Shell) -> None:
    build.native(
        workspace, shell.with_env({"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"}), "testkit"
    )


def _rust(workspace: Workspace, shell: Shell, *selection: str) -> Outcome:
    with (
        Budget.open(shell.env).acquire(shell, "nextest") as leased,
        Budget.open(leased.env).jobserver.acquire(leased) as built,
    ):
        return _nextest(workspace, built, *selection)


def _nextest(workspace: Workspace, shell: Shell, *selection: str) -> Outcome:
    metadata = json.loads(shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"))
    junit = Path(metadata["target_directory"]) / "nextest/ci/junit.xml"
    junit.unlink(missing_ok=True)
    code = shell.run(
        "cargo",
        "nextest",
        "run",
        "--workspace",
        "--all-features",
        "--locked",
        "--profile",
        "ci",
        "--no-fail-fast",
        *selection,
        check=False,
    )
    tally = Tally.junit(junit)
    if tally is None:
        return Outcome(problems=(f"nextest exited {code} and wrote no JUnit report at {junit}",))
    return Outcome(tally, () if code == 0 else (f"nextest exited {code}",))


def _install(workspace: Workspace, shell: Shell) -> None:
    shell.run("pnpm", "install")


def _wasm(workspace: Workspace, shell: Shell) -> None:
    build.wasm(workspace, shell)


def _affected(workspace: Workspace, shell: Shell) -> Outcome | None:
    selected = rust.affected(workspace, shell)
    if selected is None:
        shell.say("No Rust crate changed in the working-copy change.")
        return None
    return _rust(workspace, shell, "-E", selected)


def _lane(name: str) -> Body:
    return lambda workspace, shell: test.lane(workspace, shell, name)


STEPS: dict[str, Body] = {
    "install": _install,
    "bindings": bindings.bindings,
    "contract": check.contract,
    "fmt": check.fmt,
    "check": check.vp,
    "dead": check.dead,
    "clippy": check.clippy,
    "native": _native,
    "wasm": _wasm,
    "deploy": _deploy,
    "rust": _rust,
    **{lane: _lane(lane) for lane in LANES},
    "browser": test.browser,
    "smoke": test.smoke,
}


# The definition of done for a lane: what its change touches, judged by the same gates CI runs.
VERIFY: dict[str, Body] = {
    "contract": check.contract,
    "check": check.vp,
    "affected": _affected,
    "mutants": mutants.diff,
}


def validate(
    workspace: Workspace,
    shell: Shell,
    name: str,
    directory: Path,
    *,
    steps: list[str],
    bodies: dict[str, Body],
) -> Report:
    directory.mkdir(parents=True, exist_ok=True)
    report = Report(name, directory)
    for step in steps:
        body = bodies[step]
        print(f"== {step} {time.strftime('%H:%M:%S')}", file=sys.stderr, flush=True)
        done = report.step(step, lambda log, body=body: body(workspace, shell.logged(log)))
        print(done.line(), file=sys.stderr, flush=True)
    return report


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> Outcome:
    unknown = {*args.skip, *args.only} - STEPS.keys()
    if unknown:
        raise Failure(f"unknown steps {sorted(unknown)}; the steps are {', '.join(STEPS)}")
    skipped = {*args.skip, *(["deploy"] if args.no_deploy else [])}
    steps = [step for step in (args.only or STEPS) if step not in skipped]
    name = args.name or time.strftime("%Y%m%d-%H%M%S")
    directory = args.out or Path(tempfile.gettempdir()) / "convex-embedded-validate" / name
    with Budget.open(shell.env).acquire(shell, "validate", whole=True) as leased:
        report = validate(
            workspace, leased, f"validate {name}", directory, steps=steps, bodies=STEPS
        )
    print(report.summary(), end="")
    print(f"report: {directory / 'report.json'}")
    return Outcome(
        problems=() if report.ok else (f"validation failed; see {directory / 'summary.txt'}",)
    )


def _verify(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> Outcome:
    name = args.name or time.strftime("%Y%m%d-%H%M%S")
    directory = args.out or Path(tempfile.gettempdir()) / "convex-embedded-verify" / name
    report = validate(
        workspace, shell, f"verify {name}", directory, steps=list(VERIFY), bodies=VERIFY
    )
    print(report.summary(), end="")
    print(f"report: {directory / 'report.json'}")
    return Outcome(
        problems=() if report.ok else (f"verification failed; see {directory / 'summary.txt'}",)
    )


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "verify",
        "A lane's definition of done: the contract check, vp check, the Rust tests the change "
        "affects, and cargo-mutants over the change, as one report like validate's.",
        _verify,
    )
    parser.add_argument("name", nargs="?", help="the report's name (default: a timestamp)")
    parser.add_argument(
        "--out", type=Path, help="report directory (default: $TMPDIR/convex-embedded-verify/<name>)"
    )
    parser = command(
        commands,
        "validate",
        "The full suite in this checkout, step by step, with each step's output in its own log "
        "and one report (report.json, summary.txt) that reads nextest JUnit and vitest JSON. "
        f"Steps: {', '.join(STEPS)}. The deploy step pushes the root and fixture deployments.",
        _run,
    )
    parser.add_argument("name", nargs="?", help="the report's name (default: a timestamp)")
    parser.add_argument(
        "--out",
        type=Path,
        help="report directory (default: $TMPDIR/convex-embedded-validate/<name>)",
    )
    parser.add_argument("--no-deploy", action="store_true", help="skip the deploy step")
    parser.add_argument("--skip", nargs="+", default=[], metavar="STEP")
    parser.add_argument("--only", nargs="+", default=[], metavar="STEP")
