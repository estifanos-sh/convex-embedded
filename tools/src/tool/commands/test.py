import argparse
import json
import os
import re
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

from tool import mobile
from tool.commands import build
from tool.core.budget import Budget, Lease
from tool.core.command import Commands, command
from tool.core.report import Outcome, Tally
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

VITEST_CONFIG = ("--config", "tests/vite.config.ts")
ANSI = re.compile(r"\x1b\[[0-9;]*m")


DEFAULT = ("unit", "demo-unit", "storage", "runtime", "server", "surface")
# A lane here fails unless it runs at least one test and fails and skips none.
EVIDENCE = (*DEFAULT, "cost", "demo", "remote")
# Long-running suites that report failures but hold no evidence rule.
PLAIN = ("soak", "gauntlet", "wal-fence")
BROWSER = ("browser", "webkit", "paged-chromium", "paged-webkit")
# The browser lanes whose hosted tests skip when no deployment is on this revision's contract.
HOSTED = ("browser", "webkit")


def vitest(
    workspace: Workspace,
    shell: Shell,
    project: str,
    *extra: str,
    env: dict[str, str | None] | None = None,
) -> Tally | None:
    """One vitest project, run with a JSON report; the tally is `None` when it wrote none."""
    with (
        Budget.open(shell.env).acquire(shell, f"vitest {project}") as leased,
        tempfile.TemporaryDirectory(prefix=f"embedded-{project}-") as scratch,
    ):
        sized = any("maxWorkers" in arg for arg in extra)
        lease = Lease.decode(leased.env)
        report = Path(scratch) / f"{project}.json"
        leased.run(
            workspace.vp,
            "test",
            "run",
            *VITEST_CONFIG,
            "--project",
            project,
            "--reporter=default",
            "--reporter=json",
            f"--outputFile.json={report}",
            *([] if sized or lease is None else [f"--maxWorkers={lease.cores}"]),
            *extra,
            cwd=workspace.package,
            env={**workspace.environment(), **(env or {})},
            check=False,
        )
        return Tally.vitest(report)


def evidenced(lane: str, tally: Tally | None, skips: bool = False) -> Outcome:
    """A lane passes only by running at least one test, failing none, and skipping none."""
    if tally is None:
        return Outcome(
            problems=(f"The {lane} lane wrote no JSON report, so nothing shows it ran.",)
        )
    if tally.executed == 0:
        return Outcome(tally, (f"The {lane} lane executed no tests.",))
    if tally.failed > 0:
        return Outcome(tally, (f"The {lane} lane reported {tally.failed} failing tests.",))
    if tally.skipped > 0 and not skips:
        return Outcome(tally, (f"The {lane} lane skipped or deferred {tally.skipped} tests.",))
    return Outcome(tally)


def lane(workspace: Workspace, shell: Shell, name: str, *files: str) -> Outcome:
    if name == "demo":
        shell.run("pnpm", "--filter", "@estifanos-sh/convex-embedded-demo-browser-vite", "build")
    extra = ("--maxWorkers=1",) if name == "runtime" else ()
    tally = vitest(workspace, shell, name, *extra, *files)
    if name in PLAIN:
        failed = tally is None or tally.failed > 0
        return Outcome(tally, (f"The {name} lane failed.",) if failed else ())
    return evidenced(name, tally)


def default(workspace: Workspace, shell: Shell) -> Outcome:
    shell.run(workspace.vp, "pack", cwd=workspace.package)
    outcome = Outcome()
    for name in DEFAULT:
        outcome += lane(workspace, shell, name)
    return outcome


def browser(workspace: Workspace, shell: Shell) -> Outcome:
    """The Chromium and WebKit lanes; hosted tests run only against a deployment on this contract."""
    unhosted = _unhosted(workspace, shell)
    if unhosted is not None:
        shell.say(f"Hosted browser tests are skipped: {unhosted}")
    shell.run(workspace.vp, "pack", cwd=workspace.package)
    build.wasm(workspace, shell)
    build.wasm(workspace, shell, testkit=True)
    env: dict[str, str | None] = {} if unhosted is None else {"CONVEX_EMBEDDED_HOSTED": "off"}
    outcome = Outcome()
    for name in BROWSER:
        tally = vitest(workspace, shell, name, env=env)
        outcome += evidenced(name, tally, skips=unhosted is not None and name in HOSTED)
    if unhosted is not None and outcome.tally is not None:
        contract = workspace.contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID")
        shell.say(
            f"{outcome.tally.skipped} hosted browser tests did not run: {unhosted} Set "
            f"VITE_CONVEX_URL to a deployment at contract {contract} to run them."
        )
    return outcome


def _unhosted(workspace: Workspace, shell: Shell) -> str | None:
    """Why the hosted browser tests cannot run against the configured deployment, or `None`."""
    remote = workspace.deployment_url()
    if not remote:
        return "VITE_CONVEX_URL names no deployment."
    url = urlparse(remote)
    if url.scheme != "https":
        return f"hosted browser tests need an HTTPS Convex URL, received {remote}."
    deployment = workspace.value("CONVEX_DEPLOYMENT")
    if deployment:
        name = deployment.split(":", 1)[-1]
        if not (url.hostname or "").startswith(f"{name}."):
            raise Failure(f"CONVEX_DEPLOYMENT {deployment} does not match VITE_CONVEX_URL {remote}")
    contract = workspace.contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID")
    origin = f"{url.scheme}://{url.netloc}"
    answer = _query(
        origin, "embedded:pull", {"request": {"kind": "identity", "contractIds": [contract]}}
    )
    if answer.get("status") == "success":
        found = (answer.get("value") or {}).get("contractId")
    else:
        data = answer.get("errorData")
        if not isinstance(data, dict) or data.get("code") != "EMBEDDED_PROTOCOL_MISMATCH":
            raise Failure(f"identity query to {origin} failed: {answer.get('errorMessage')}")
        expected = data.get("expected") or ["unknown"]
        found = expected[0] if isinstance(expected[0], str) else "unknown"
    if found != contract:
        return f"the deployment at {origin} is at contract {found or 'missing'}, this revision at {contract}."
    shell.say(f"Verified Embedded deployment {origin} at contract {contract}.")
    return None


def _query(origin: str, path: str, args: dict[str, Any]) -> dict[str, Any]:
    body = json.dumps({"path": path, "args": args, "format": "json"}).encode()
    request = urllib.request.Request(
        f"{origin}/api/query", body, {"Content-Type": "application/json"}, method="POST"
    )
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        return json.load(error)


def smoke(workspace: Workspace, shell: Shell) -> None:
    shell.run("node", "tests/node/smoke.ts", cwd=workspace.package)


def stress(workspace: Workspace, shell: Shell) -> None:
    shell.run("node", "tests/node/stress.ts", cwd=workspace.package)


def bun(workspace: Workspace, shell: Shell) -> Outcome:
    """`bun test`, then a `bun build --compile` binary that must run with no addon on disk."""
    target = re.sub(r"-musl$", "-gnu", build.native_target())
    addon = workspace.package / "dist/native" / target / "convex-embedded.node"
    if shutil.which("bun") is None:
        raise Failure("the Bun lane needs `bun` on PATH; install it from https://bun.sh")
    if not addon.exists():
        raise Failure(f"the Bun lane needs {addon}; run `uv run tool build native` first")
    run = subprocess.run(
        ["bun", "test", "./tests/bun/client.ts"],
        cwd=workspace.package,
        capture_output=True,
        text=True,
        check=False,
    )
    # `bun test` writes its report to stderr, so both streams are read.
    output = run.stdout + run.stderr
    shell.say(output)
    output = ANSI.sub("", output)
    passed = int(m.group(1)) if (m := re.search(r"^\s*(\d+) pass$", output, re.M)) else 0
    failed = int(m.group(1)) if (m := re.search(r"^\s*(\d+) fail$", output, re.M)) else 0
    tally = Tally(passed + failed, failed)
    if run.returncode != 0 or failed > 0:
        return Outcome(
            tally, (f"The Bun lane exited {run.returncode} with {failed} failing tests.",)
        )
    if passed == 0:
        return Outcome(tally, ("The Bun lane executed no tests.",))
    # `bun build --compile` embeds an addon only for a literal `require` specifier; running the
    # binary from an otherwise empty directory is what tells an embedded addon from a found one.
    with tempfile.TemporaryDirectory(prefix="convex-embedded-bun-compile-") as scratch:
        work = Path(scratch)
        binary = work / "convex-embedded"
        shell.run(
            "bun",
            "build",
            "--compile",
            workspace.package / "tests/bun/cli.ts",
            "--outfile",
            binary,
            cwd=work,
        )
        bare = Shell(
            work,
            {
                "CONVEX_EMBEDDED_DB": str(work / "db.sqlite3"),
                "PATH": "/usr/bin:/bin",
                **({"NODE_ENV": os.environ["NODE_ENV"]} if "NODE_ENV" in os.environ else {}),
            },
        )
        bare.read(binary, "send", "compiled")
        listed = bare.read(binary, "list")
        if listed.strip() != "compiled":
            return Outcome(tally, (f"The compiled Bun binary listed {listed!r}.",))
        shell.say(
            f"Compiled single-file binary: {binary.stat().st_size / 1048576:.1f} MB, ran with no addon on disk."
        )
    return Outcome(tally)


def mobile_compile(workspace: Workspace, shell: Shell, platform: str) -> None:
    """Links the package into a throwaway Expo app and compiles it for one platform."""
    name = "EmbeddedNativeCompile"
    with tempfile.TemporaryDirectory(prefix="convex-embedded-expo-") as scratch:
        work = Path(scratch)
        (work / "package.json").write_text(
            json.dumps(
                {
                    "name": "embedded-native-compile",
                    "private": True,
                    "version": "0.0.0",
                    "packageManager": "pnpm@11.5.2",
                    "dependencies": {
                        "@estifanos-sh/convex-embedded": f"link:{workspace.package}",
                        "expo": "~54.0.34",
                        "expo-crypto": "~15.0.9",
                        "react": "19.1.0",
                        "react-native": "0.81.5",
                    },
                },
                indent=2,
            )
            + "\n"
        )
        (work / "app.json").write_text(
            json.dumps(
                {
                    "expo": {
                        "name": name,
                        "slug": "embedded-native-compile",
                        "version": "0.0.0",
                        "ios": {"bundleIdentifier": "dev.convex.embeddedcompile"},
                        "android": {"package": "dev.convex.embeddedcompile"},
                    }
                },
                indent=2,
            )
            + "\n"
        )
        (work / "App.js").write_text(
            "import React from 'react';\nexport default function App() { return null; }\n"
        )
        shell.run("pnpm", "install", "--ignore-workspace", cwd=work)
        shell.run(
            "pnpm", "exec", "expo", "prebuild", "--platform", platform, "--no-install", cwd=work
        )
        if platform == "ios":
            ios = work / "ios"
            shell.run("pod", "install", cwd=ios, env={"RCT_NEW_ARCH_ENABLED": "1"})
            provider = (
                ios / "Pods/Target Support Files" / f"Pods-{name}" / "ExpoModulesProvider.swift"
            ).read_text()
            for expected in ("import ConvexEmbeddedNative", "ConvexEmbeddedNativeModule.self"):
                if expected not in provider:
                    raise Failure(f"Expo autolinking provider is missing {expected}")
            derived = work / "derived"
            shell.run(
                "xcodebuild",
                "-workspace",
                f"{name}.xcworkspace",
                "-scheme",
                name,
                "-configuration",
                "Debug",
                "-sdk",
                "iphoneos",
                "-destination",
                "generic/platform=iOS",
                "-derivedDataPath",
                derived,
                "CODE_SIGNING_ALLOWED=NO",
                "ONLY_ACTIVE_ARCH=NO",
                "build",
                cwd=ios,
            )
            app = derived / f"Build/Products/Debug-iphoneos/{name}.app"
            symbols = {
                line.strip().removeprefix("_")
                for binary in (app / name, app / f"{name}.debug.dylib")
                if binary.exists()
                for line in shell.read("xcrun", "nm", "-gUj", binary, cwd=ios).splitlines()
            }
            if not {"cem_bridge_contract_id", "cem_wire_contract_id"} <= symbols:
                raise Failure(
                    "compiled Expo app is missing the Convex Embedded native storage symbols"
                )
        else:
            android = work / "android"
            jdk = os.environ.get("JAVA_HOME") or next(
                (
                    path
                    for path in (
                        "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
                        "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
                    )
                    if Path(path).exists()
                ),
                None,
            )
            sdk = mobile.android_sdk(workspace)
            env: dict[str, str | None] = {
                **({"JAVA_HOME": jdk} if jdk else {}),
                **({"ANDROID_HOME": str(sdk), "ANDROID_SDK_ROOT": str(sdk)} if sdk else {}),
            }
            abis = ",".join(mobile.slices(workspace, mobile.ANDROID_ABIS))
            shell.run(
                android / "gradlew",
                ":app:assembleDebug",
                f"-PreactNativeArchitectures={abis}",
                "--no-daemon",
                cwd=android,
                env=env,
            )


SPECIAL = ("browser", "bun", "smoke", "stress", "mobile")


def run_lane(
    workspace: Workspace,
    shell: Shell,
    name: str,
    platform: str | None = None,
    files: tuple[str, ...] = (),
) -> Outcome | None:
    match name:
        case "default":
            return default(workspace, shell)
        case "browser":
            return browser(workspace, shell)
        case "bun":
            return bun(workspace, shell)
        case "smoke":
            return smoke(workspace, shell)
        case "stress":
            return stress(workspace, shell)
        case "mobile":
            if platform not in ("ios", "android"):
                raise Failure("`tool test mobile` needs ios or android")
            return mobile_compile(workspace, shell, platform)
        case _:
            if name not in (*EVIDENCE, *PLAIN):
                raise Failure(f"unknown lane {name!r}")
            return lane(workspace, shell, name, *files)


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> Outcome | None:
    with (
        Budget.open(shell.env).acquire(shell, f"test {args.lane}") as leased,
        Budget.open(leased.env).jobserver.acquire(leased) as built,
    ):
        filters = (*args.file, *(("-t", args.name) if args.name else ()))
        return run_lane(workspace, built, args.lane, args.platform, filters)


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "test",
        "Run a test lane: a vitest project (unit, demo-unit, storage, runtime, server, surface, "
        "cost, remote, demo, soak, gauntlet, wal-fence), or browser, bun, smoke, stress, "
        "mobile <ios|android>. With no lane, the default vitest lanes after `vp pack`.",
        _run,
    )
    parser.add_argument("lane", nargs="?", default="default")
    parser.add_argument("platform", nargs="?", choices=["ios", "android"])
    parser.add_argument(
        "--file",
        action="append",
        default=[],
        help="a vitest lane: run only test files matching this filter (repeatable)",
    )
    parser.add_argument("--name", help="a vitest lane: run only tests whose name matches")
