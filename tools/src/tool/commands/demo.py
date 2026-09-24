import argparse
import os

from tool.commands import build
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

BROWSER = "@estifanos-sh/convex-embedded-demo-browser-vite"
EXPO = "@estifanos-sh/convex-embedded-demo-expo"
DIST = "demos/browser/vite/dist"


def _package(workspace: Workspace, shell: Shell) -> None:
    shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)


def _expo(workspace: Workspace) -> dict[str, str | None]:
    """Expo reads its deployment from `EXPO_PUBLIC_CONVEX_URL`; the workspace's `.env.local`
    supplies it unless the environment or the demo's own `.env` already does."""
    if os.environ.get("EXPO_PUBLIC_CONVEX_URL", "").strip():
        return {}
    return {"EXPO_PUBLIC_CONVEX_URL": workspace.deployment_url() or None}


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    demo = args.demo or ("expo" if args.action in {"ios", "android"} else "browser")
    match args.action, demo:
        case "dev", "browser":
            shell.run("pnpm", "--filter", BROWSER, "dev")
        case "dev", "expo":
            shell.run(
                "pnpm",
                "--filter",
                EXPO,
                "start:optimized" if args.optimized else "start",
                env=_expo(workspace),
            )
        case ("build" | "preview") as action, "browser":
            shell.run("pnpm", "--filter", BROWSER, action)
        case ("ios" | "android") as action, "expo":
            shell.run("pnpm", "--filter", EXPO, action, env=_expo(workspace))
        case "upload", "browser":
            shell.run(workspace.vp, "exec", "static-hosting", "upload", "--dist", DIST)
        case "deploy", "browser":
            _package(workspace, shell)
            build.wasm(workspace, shell)
            shell.run(
                workspace.vp,
                "exec",
                "convex",
                "deploy",
                "--cmd",
                f"pnpm --filter {BROWSER} build",
                "--cmd-url-env-var-name",
                "VITE_CONVEX_URL",
            )
            shell.run(
                workspace.vp,
                "exec",
                "static-hosting",
                "deploy",
                "--skip-build",
                "--skip-convex",
                "--dist",
                DIST,
            )
        case "convex", _:
            _package(workspace, shell)
            shell.run(workspace.vp, "exec", "convex", "dev")
        case action, demo:
            raise Failure(f"the {demo} demo has no {action} action")


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "demo",
        "The demos: dev, build, preview, upload, deploy (browser); dev, ios, android (expo); "
        "convex runs `convex dev` for the demo app (demos/app) after building the package.",
        _run,
    )
    parser.add_argument(
        "action",
        choices=["dev", "build", "preview", "upload", "deploy", "ios", "android", "convex"],
    )
    parser.add_argument("demo", nargs="?", choices=["browser", "expo"])
    parser.add_argument("--optimized", action="store_true", help="expo dev: the optimized bundle")
