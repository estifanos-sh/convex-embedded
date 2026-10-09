from enum import StrEnum
import os
from pathlib import Path
import re
import shutil
import sys
from typing import Annotated, ClassVar
from urllib.parse import urlparse

import typer

from tool.core.command import Command
from tool.core.error import MissingError
from tool.core.table import Table
from tool.core.workspace import Workspace
from tool.mobile.preflight import Preflight


class Browser(StrEnum):
    CHROMIUM = "chromium"
    WEBKIT = "webkit"


class Setup(Command):
    name = "setup"
    summary = "Prepare a checkout: .env.local, browsers, deployment URL."
    panel = "Set up"
    greedy = ("--browsers",)
    examples = (
        ("tool setup", "asks for the deployment URL"),
        ("tool setup --link", "provision a deployment and fixture"),
        ("tool setup --mobile", "also report the mobile toolchain"),
        ("tool setup --browsers chromium webkit", "a CI runner's browsers"),
    )
    NEXT: ClassVar[tuple[tuple[str, str], ...]] = (
        ("uv run tool test", "the default vitest lanes"),
        ("uv run tool demo dev", "the browser demo"),
        ("uv run tool demo dev expo", "the Expo demo"),
        ("uv run tool setup --mobile", "what an iOS or Android build still needs"),
    )

    @Command.line
    def run(
        self,
        *,
        mobile: Annotated[bool, typer.Option(help="Also report the mobile toolchain.")] = False,
        link: Annotated[
            bool,
            typer.Option(help="Provision a Convex dev deployment, and the remote lane's fixture."),
        ] = False,
        yes: Annotated[bool, typer.Option("--yes", help="Never prompt.")] = False,
        browsers: Annotated[
            list[Browser] | None,
            typer.Option(
                metavar="BROWSER...",
                help=(
                    "Only install these Playwright browsers (chromium, webkit) with their system "
                    "dependencies, as a CI runner needs, and prepare nothing else."
                ),
                show_default=False,
            ),
        ] = None,
    ) -> None:
        if browsers:
            self.shell.run(
                self.workspace.vp,
                "exec",
                "playwright",
                "install",
                "--with-deps",
                *browsers,
                cwd=self.workspace.package,
            )
            return
        self.env_file()
        self.browsers()
        if mobile:
            Preflight(self.workspace, self.shell).report()
        interactive = sys.stdin.isatty() and not os.environ.get("CI") and not yes
        self.deployment(interactive=interactive, link=link)
        if link:
            self.fixture()
        url = self.workspace.deployment_url()
        if not url:
            fix = f"set VITE_CONVEX_URL in {self.workspace.env_path}"
            raise MissingError(what="Convex deployment URL", fix=fix)
        rows = (
            (("deployment", "label"), (url, "ok")),
            (("env", "label"), (str(self.workspace.env_path), "dim")),
            *(
                (("next" if index == 0 else "", "label"), (f"{line}  # {what}", "hit"))
                for index, (line, what) in enumerate(self.NEXT)
            ),
        )
        self.output.table(Table(("", ""), rows))

    def env_file(self) -> None:
        env_path = self.workspace.env_path
        if env_path.exists():
            return
        example = self.workspace.root / ".env.example"
        template = example.read_text() if example.exists() else ""
        env_path.write_text(re.sub(r"^([A-Z0-9_]+)=.*$", r"\1=", template, flags=re.MULTILINE))
        self.output.result(f"Created {env_path} from .env.example.")

    def browsers(self) -> None:
        playwright = (self.workspace.vp, "exec", "playwright", "install", "chromium", "webkit")
        if self.shell.run(*playwright, cwd=self.workspace.package, check=False):
            self.output.warning(
                "Could not install the Playwright browsers; the browser and webkit lanes will "
                "report that they ran no tests until `vp exec playwright install chromium webkit` "
                "succeeds.",
            )

    def deployment(self, *, interactive: bool, link: bool) -> None:
        env_path = self.workspace.env_path
        url = self.workspace.deployment_url()
        if url:
            stored = Workspace.dotenv(env_path)
            if not (stored.get("VITE_CONVEX_URL") or stored.get("CONVEX_URL")):
                self.write("VITE_CONVEX_URL", url)
                self.output.result(f"Persisted VITE_CONVEX_URL to {env_path}.")
        elif not interactive:
            raise MissingError(
                what="Convex deployment URL",
                fix=(
                    f"set VITE_CONVEX_URL in {env_path} or the environment, or run "
                    "`uv run tool setup` in an interactive terminal"
                ),
            )
        elif link:
            self.output.result(
                "Provisioning a Convex dev deployment with `convex dev --once --configure`...",
            )
            self.shell.run(
                self.workspace.vp,
                "exec",
                "convex",
                "dev",
                "--once",
                "--configure",
                tty=True,
            )
        else:
            while not self.https(
                answer := input(
                    "Convex deployment URL from `npx convex dashboard` (https://...): ",
                ).strip(),
            ):
                self.output.warning("Enter a valid https:// Convex URL, or press Ctrl-C to cancel.")
            self.write("VITE_CONVEX_URL", answer)
            self.output.result(f"Set VITE_CONVEX_URL in {env_path}.")

    FIXTURE_PROJECT = "convex-embedded-fixture"
    # What `convex dev --configure` writes into a new project directory beside the deployment:
    # the CLI's AI guidance and agent skills, none of which the fixture keeps.
    AI_FILES = ("AGENTS.md", "CLAUDE.md", ".agents", ".claude", "skills-lock.json")

    def fixture(self) -> None:
        """Provision the remote lane's fixture: its project, deployment and admin key.

        Each step runs only when the fixture's `.env.local` lacks what it provides, and no secret
        passes through output.
        """
        directory = self.workspace.package / "tests/fixture"
        env = directory / ".env.local"
        stored = Workspace.dotenv(env)
        if not stored.get("CONVEX_DEPLOYMENT"):
            team = re.search(r"# team: ([^,\s]+)", self.workspace.env_path.read_text())
            if team is None:
                raise MissingError(what="the Convex team", fix="run `uv run tool setup --link`")
            self.shell.run(
                self.workspace.bin("convex"),
                "dev",
                "--once",
                "--configure",
                "new",
                "--team",
                team.group(1),
                "--project",
                self.FIXTURE_PROJECT,
                cwd=directory,
            )
            for name in self.AI_FILES:
                path = directory / name
                if path.is_dir():
                    shutil.rmtree(path)
                else:
                    path.unlink(missing_ok=True)
            shutil.rmtree(directory / "convex/_generated/ai", ignore_errors=True)
        if not Workspace.dotenv(env).get("CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY"):
            with self.workspace.temporary("fixture-key-") as scratch:
                saved = Path(scratch) / "key.env"
                self.shell.read(
                    self.workspace.bin("convex"),
                    "deployment",
                    "token",
                    "create",
                    "fixture-tests",
                    "--save-env",
                    saved,
                    cwd=directory,
                )
                key = Workspace.dotenv(saved).get("CONVEX_DEPLOY_KEY", "")
            if not key:
                raise MissingError(what="the fixture's deploy key", fix="check `convex login`")
            current = env.read_text() if env.exists() else ""
            kept = [
                line
                for line in current.splitlines()
                if not line.startswith("CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY=")
            ]
            env.write_text("\n".join([*kept, f"CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY={key}"]) + "\n")
            self.output.result(f"Wrote the fixture's admin key to {env}.")

    def write(self, name: str, value: str) -> None:
        path = self.workspace.env_path
        current = path.read_text() if path.exists() else ""
        assignment = f"{name}={value}"
        pattern = re.compile(rf"^{name}=.*$", re.MULTILINE)
        if pattern.search(current):
            path.write_text(pattern.sub(assignment, current))
            return
        separator = "\n" if current and not current.endswith("\n") else ""
        path.write_text(f"{current}{separator}{assignment}\n")

    @staticmethod
    def https(value: str) -> bool:
        url = urlparse(value)
        return url.scheme == "https" and bool(url.netloc)
