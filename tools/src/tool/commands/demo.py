from enum import StrEnum
import os
from typing import TYPE_CHECKING, ClassVar, override

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.error import MissingError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace
    from pathlib import Path


class Action(StrEnum):
    DEV = "dev"
    BUILD = "build"
    PREVIEW = "preview"
    UPLOAD = "upload"
    DEPLOY = "deploy"
    EXPORT = "export"
    IOS = "ios"
    ANDROID = "android"
    CONVEX = "convex"


class App(StrEnum):
    BROWSER = "browser"
    EXPO = "expo"


class Demo(Command):
    name = "demo"
    summary = (
        "The demos: dev, build, preview, upload, deploy (browser); dev, ios, android, export "
        "(expo: the iOS and Android bundles); convex runs `convex dev` for the demo app "
        "(demos/app) after building the package."
    )

    BROWSER: ClassVar[str] = "demos/browser/vite"
    EXPO: ClassVar[str] = "demos/expo"
    DIST: ClassVar[str] = "demos/browser/vite/dist"
    PLATFORMS: ClassVar[tuple[str, ...]] = ("ios", "android")

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("action", choices=list(Action))
        parser.add_argument("demo", nargs="?", choices=list(App))
        parser.add_argument(
            "--optimized",
            action="store_true",
            help="expo dev: the optimized bundle",
        )

    @override
    def run(self, args: Namespace) -> None:
        demo = args.demo or (
            App.EXPO if args.action in {Action.IOS, Action.ANDROID, Action.EXPORT} else App.BROWSER
        )
        if args.action == Action.CONVEX:
            self.package()
            self.shell.run(self.workspace.vp, "exec", "convex", "dev", tty=True)
        elif demo == App.EXPO:
            self.native(args.action, optimized=args.optimized)
        else:
            self.web(args.action)

    def web(self, action: Action) -> None:
        match action:
            case Action.DEV:
                self.package()
                self.shell.run(self.workspace.vp, "dev", cwd=self.browser, tty=True)
            case Action.BUILD:
                self.build()
            case Action.PREVIEW:
                self.shell.run(self.workspace.vp, "preview", cwd=self.browser, tty=True)
            case Action.UPLOAD:
                self.shell.run(
                    self.workspace.vp,
                    "exec",
                    "static-hosting",
                    "upload",
                    "--dist",
                    self.DIST,
                )
            case Action.DEPLOY:
                self.deploy()
            case _:
                raise MissingError(what=f"a {action} action for the browser demo")

    def native(self, action: Action, *, optimized: bool) -> None:
        match action:
            case Action.DEV:
                self.package()
                minified = ("--no-dev", "--minify") if optimized else ()
                self.expo("start", "--dev-client", *minified, tty=True)
            case Action.IOS | Action.ANDROID:
                self.package()
                with Budget.open(self.shell.env).jobserver.acquire(
                    self.shell,
                    f"build mobile {action}",
                ) as built:
                    Build(self.workspace, built, self.output).mobile(
                        action,
                        prepare=True,
                        dry_run=False,
                    )
                self.expo(f"run:{action}", "--no-bundler")
            case Action.EXPORT:
                self.package()
                for platform in self.PLATFORMS:
                    self.expo("export", "--platform", platform, "--output-dir", f"dist/{platform}")
            case _:
                raise MissingError(what=f"a {action} action for the expo demo")

    @property
    def browser(self) -> Path:
        return self.workspace.root / self.BROWSER

    def build(self) -> None:
        """Build the browser demo's bundle into `demos/browser/vite/dist`."""
        self.package()
        self.shell.run(self.workspace.vp, "build", cwd=self.browser)

    def expo(self, *args: str, tty: bool = False) -> None:
        self.shell.run(
            self.workspace.vp,
            "exec",
            "expo",
            *args,
            cwd=self.workspace.root / self.EXPO,
            env=self.deployment(),
            tty=tty,
        )

    def package(self) -> None:
        Build(self.workspace, self.shell, self.output).ts()

    def deploy(self) -> None:
        self.package()
        Build(self.workspace, self.shell, self.output).wasm()
        self.shell.run(
            self.workspace.vp,
            "exec",
            "convex",
            "deploy",
            "--cmd",
            "uv run tool demo build",
            "--cmd-url-env-var-name",
            "VITE_CONVEX_URL",
        )
        self.shell.run(
            self.workspace.vp,
            "exec",
            "static-hosting",
            "deploy",
            "--skip-build",
            "--skip-convex",
            "--dist",
            self.DIST,
        )

    def deployment(self) -> dict[str, str | None]:
        """Return Expo's deployment, `EXPO_PUBLIC_CONVEX_URL`, from the workspace `.env.local`.

        The environment or the demo's own `.env` wins when either already sets it.
        """
        if os.environ.get("EXPO_PUBLIC_CONVEX_URL", "").strip():
            return {}
        return {"EXPO_PUBLIC_CONVEX_URL": self.workspace.deployment_url() or None}
