import argparse
import os
import re
import sys
from urllib.parse import urlparse

from tool import mobile
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace, env_file


def _write(workspace: Workspace, name: str, value: str) -> None:
    path = workspace.env_path
    current = path.read_text() if path.exists() else ""
    assignment = f"{name}={value}"
    pattern = re.compile(rf"^{name}=.*$", re.M)
    if pattern.search(current):
        path.write_text(pattern.sub(assignment, current))
        return
    separator = "\n" if current and not current.endswith("\n") else ""
    path.write_text(f"{current}{separator}{assignment}\n")


def _https(value: str) -> bool:
    return urlparse(value).scheme == "https" and bool(urlparse(value).netloc)


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    interactive = sys.stdin.isatty() and not os.environ.get("CI") and not args.yes
    env_path = workspace.env_path
    if not env_path.exists():
        example = workspace.root / ".env.example"
        template = example.read_text() if example.exists() else ""
        env_path.write_text(re.sub(r"^([A-Z0-9_]+)=.*$", r"\1=", template, flags=re.M))
        print(f"Created {env_path} from .env.example.")
    playwright = (workspace.vp, "exec", "playwright", "install", "chromium", "webkit")
    if shell.run(*playwright, cwd=workspace.package, check=False):
        print(
            "Could not install the Playwright browsers; the browser and webkit lanes will report "
            "that they ran no tests until `vp exec playwright install chromium webkit` succeeds.",
            file=sys.stderr,
        )
    if args.mobile:
        mobile.report_toolchain(workspace, shell)

    url = workspace.deployment_url()
    if url:
        stored = env_file(env_path)
        if not (stored.get("VITE_CONVEX_URL") or stored.get("CONVEX_URL")):
            _write(workspace, "VITE_CONVEX_URL", url)
            print(f"Persisted VITE_CONVEX_URL to {env_path}.")
    elif not interactive:
        raise Failure(
            f"missing Convex deployment URL. Set VITE_CONVEX_URL in {env_path} or the environment, "
            "or run `uv run tool setup` in an interactive terminal."
        )
    elif args.link:
        print("Provisioning a Convex dev deployment with `convex dev --once --configure`...")
        shell.run(workspace.vp, "exec", "convex", "dev", "--once", "--configure")
    else:
        while not _https(
            answer := input(
                "Convex deployment URL from `npx convex dashboard` (https://...): "
            ).strip()
        ):
            print("Enter a valid https:// Convex URL, or press Ctrl-C to cancel.", file=sys.stderr)
        _write(workspace, "VITE_CONVEX_URL", answer)
        print(f"Set VITE_CONVEX_URL in {env_path}.")

    url = workspace.deployment_url()
    if not url:
        raise Failure(f"missing Convex deployment URL; set VITE_CONVEX_URL in {env_path}")
    print(f"""
Convex deployment ready: {url}
Next steps:
  vp check                    # format, lint, and type-check
  uv run tool test            # the unit/storage/runtime/server/surface lanes
  uv run tool demo dev        # the browser demo
  uv run tool demo dev expo   # the Expo demo

The iOS and Android builds need a toolchain this setup does not configure; run
`uv run tool setup --mobile` to report what is missing before a build finds out for you.

Remote authorization tests also need CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY in
packages/embedded/tests/fixture/.env.local.""")


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "setup",
        "Prepare a checkout: .env.local, Playwright browsers, the deployment URL.",
        _run,
    )
    parser.add_argument("--mobile", action="store_true", help="also report the mobile toolchain")
    parser.add_argument("--link", action="store_true", help="provision a Convex dev deployment")
    parser.add_argument("--yes", action="store_true", help="never prompt")
