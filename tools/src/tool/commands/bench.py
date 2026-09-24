import argparse
import json
import re
from pathlib import Path

from tool import size
from tool.commands import build
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

RUNTIME_FLAGS = {
    "--rows": "EMBEDDED_BENCH_ROWS",
    "--iterations": "EMBEDDED_BENCH_ITERATIONS",
    "--layer": "EMBEDDED_BENCH_LAYER",
    "--out": "EMBEDDED_BENCH_OUT",
    "--warmups": "EMBEDDED_BENCH_WARMUPS",
}
CAUSAL_FLAGS = {
    "--depths": "EMBEDDED_CAUSAL_BENCH_DEPTHS",
    "--budget-ms": "EMBEDDED_CAUSAL_BENCH_BUDGET_MS",
    "--hard-limit-ms": "EMBEDDED_CAUSAL_BENCH_HARD_LIMIT_MS",
    "--operations": "EMBEDDED_CAUSAL_BENCH_OPERATIONS",
    "--out": "EMBEDDED_CAUSAL_BENCH_OUT",
    "--rounds": "EMBEDDED_CAUSAL_BENCH_ROUNDS",
    "--seed-batch": "EMBEDDED_CAUSAL_BENCH_SEED_BATCH",
    "--target-ms": "EMBEDDED_CAUSAL_BENCH_TARGET_MS",
    "--timeout-ms": "EMBEDDED_CAUSAL_BENCH_TIMEOUT_MS",
    "--writers": "EMBEDDED_CAUSAL_BENCH_WRITERS",
}
MERGE_SMOKE = (
    ("merge", "engine", "engine/text_apply_linear/64", "--exact"),
    ("merge", "engine", "engine/text_apply_concurrent_reverse/1024", "--exact"),
    ("storage", "merge", "storage/merge/"),
)
SMOKE_TIMING = (
    "--sample-size",
    "10",
    "--warm-up-time",
    "0.01",
    "--measurement-time",
    "0.05",
    "--noplot",
)
NODE_BENCH = (
    "--config",
    "tests/config/bench.ts",
    "--project",
    "bench",
    "--disableConsoleIntercept",
)


def _flags(args: list[str], names: dict[str, str]) -> dict[str, str | None]:
    """The environment a suite reads, from `--flag value` pairs; an unknown flag is refused."""
    env: dict[str, str | None] = {}
    rest = iter(args)
    for flag in rest:
        if flag not in names:
            raise Failure(f"unknown flag {flag}; the suite takes {', '.join(names)}")
        value = next(rest, None)
        if value is None:
            raise Failure(f"{flag} requires a value")
        env[names[flag]] = value
    return env


def runtime(workspace: Workspace, shell: Shell, args: list[str]) -> None:
    """The node runtime benchmarks, then the cold-start pass; native layers build the addon."""
    smoke = "--smoke" in args
    env = {
        **workspace.environment(),
        **_flags([arg for arg in args if arg != "--smoke"], RUNTIME_FLAGS),
    }
    if smoke:
        env["EMBEDDED_BENCH_SMOKE"] = "1"
    layers = (env.get("EMBEDDED_BENCH_LAYER") or "all").split(",")
    if any(layer.strip() != "memory" for layer in layers):
        build.native(workspace, shell)
    out = env.get("EMBEDDED_BENCH_OUT")
    shell.run(
        workspace.vp,
        "test",
        "bench",
        *NODE_BENCH,
        *(["--outputJson", str(workspace.package / out)] if out else []),
        cwd=workspace.package,
        env=env,
    )
    if out:
        env["EMBEDDED_BENCH_OUT"] = re.sub(r"(\.json)?$", ".cold.json", out, count=1)
    shell.run(
        workspace.vp,
        "test",
        "run",
        *NODE_BENCH,
        "tests/bench/runtime.ts",
        cwd=workspace.package,
        env=env,
    )


def causal(workspace: Workspace, shell: Shell, args: list[str]) -> None:
    env = {**workspace.environment(), "EMBEDDED_BENCH_CAUSAL": "1", **_flags(args, CAUSAL_FLAGS)}
    shell.run(
        workspace.vp,
        "test",
        "run",
        "--config",
        "tests/vite.config.ts",
        "--project",
        "causal",
        "--disableConsoleIntercept",
        "tests/bench/causal.ts",
        cwd=workspace.package,
        env=env,
    )


def sizes(workspace: Workspace, shell: Shell, args: list[str]) -> None:
    parser = argparse.ArgumentParser(prog="tool bench size")
    parser.add_argument("--out", type=Path, help="write the report as JSON here")
    parser.add_argument("--compare", type=Path, help="a previous JSON report to compare with")
    parser.add_argument("--json", action="store_true", help="print the report as JSON")
    parser.add_argument("--no-cargo", action="store_true", help="skip the cargo tree evidence")
    options = parser.parse_args(args)
    value = size.report(workspace, shell, cargo=not options.no_cargo)
    if options.out:
        options.out.write_text(json.dumps(value, indent=2) + "\n")
    if options.json:
        print(json.dumps(value, indent=2))
        return
    previous = json.loads(options.compare.read_text()) if options.compare else None
    print(size.render(value, previous, str(options.compare) if options.compare else None))


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    match args.suite:
        case "run":
            runtime(workspace, shell, args.args)
        case "causal":
            causal(workspace, shell, args.args)
        case "size":
            sizes(workspace, shell, args.args)
        case "fold-cost":
            env = {"EMBEDDED_FOLD_COST_100K": "1"} if "--full" in args.args else {}
            shell.run(
                workspace.bin("tsx"), "tests/bench/fold-cost.ts", cwd=workspace.package, env=env
            )
        case _:
            for crate, bench, *filters in MERGE_SMOKE:
                shell.run(
                    "cargo", "bench", "-p", crate, "--bench", bench, "--", *filters, *SMOKE_TIMING
                )


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "bench",
        "Benchmarks: the node runtime suite (run: --smoke, --rows, --iterations, --layer, --out, "
        "--warmups), causal settlement (causal: --rounds, --depths, --writers, --operations, "
        "--budget-ms, ...), the package size report (size: --out, --compare, --json, --no-cargo), "
        "the fold byte model (fold-cost: --full for 100k groups), or the Rust merge smoke (merge).",
        _run,
    )
    parser.add_argument(
        "suite", nargs="?", default="run", choices=["run", "causal", "size", "fold-cost", "merge"]
    )
    parser.set_defaults(passthrough=True)
