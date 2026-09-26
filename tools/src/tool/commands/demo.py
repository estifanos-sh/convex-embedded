from enum import StrEnum
import os
from typing import TYPE_CHECKING, ClassVar, override

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import MissingError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Action(StrEnum):
    DEV = "dev"
    BUILD = "build"
    PREVIEW = "preview"
    UPLOAD = "upload"
    DEPLOY = "deploy"
    IOS = "ios"
    ANDROID = "android"
    CONVEX = "convex"


class App(StrEnum):
    BROWSER = "browser"
    EXPO = "expo"


class Demo(Command):
    name = "demo"
    summary = (
        "The demos: dev, build, preview, upload, deploy (browser); dev, ios, android (expo); "
        "convex runs `convex dev` for the demo app (demos/app) after building the package."
    )

    BROWSER: ClassVar[str] = "@estifanos-sh/convex-embedded-demo-browser-vite"
    EXPO: ClassVar[str] = "@estifanos-sh/convex-embedded-demo-expo"
    DIST: ClassVar[str] = "demos/browser/vite/dist"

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
            App.EXPO if args.action in {Action.IOS, Action.ANDROID} else App.BROWSER
        )
        match args.action, demo:
            case Action.DEV, App.BROWSER:
                self.shell.run("pnpm", "--filter", self.BROWSER, "dev", tty=True)
            case Action.DEV, App.EXPO:
                start = "start:optimized" if args.optimized else "start"
                self.shell.run("pnpm", "--filter", self.EXPO, start, env=self.expo(), tty=True)
            case (Action.BUILD | Action.PREVIEW) as action, App.BROWSER:
                self.shell.run("pnpm", "--filter", self.BROWSER, action)
            case (Action.IOS | Action.ANDROID) as action, App.EXPO:
                self.shell.run("pnpm", "--filter", self.EXPO, action, env=self.expo())
            case Action.UPLOAD, App.BROWSER:
                self.shell.run(
                    self.workspace.vp,
                    "exec",
                    "static-hosting",
                    "upload",
                    "--dist",
                    self.DIST,
                )
            case Action.DEPLOY, App.BROWSER:
                self.deploy()
            case Action.CONVEX, _:
                self.package()
                self.shell.run(self.workspace.vp, "exec", "convex", "dev", tty=True)
            case action, demo:
                raise MissingError(what=f"a {action} action for the {demo} demo")

    def package(self) -> None:
        self.shell.run(self.workspace.vp, "run", "build:ts", cwd=self.workspace.package)

    def deploy(self) -> None:
        self.package()
        Build(self.workspace, self.shell, self.output).wasm()
        self.shell.run(
            self.workspace.vp,
            "exec",
            "convex",
            "deploy",
            "--cmd",
            f"pnpm --filter {self.BROWSER} build",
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

    def expo(self) -> dict[str, str | None]:
        """Return Expo's deployment, `EXPO_PUBLIC_CONVEX_URL`, from the workspace `.env.local`.

        The environment or the demo's own `.env` wins when either already sets it.
        """
        if os.environ.get("EXPO_PUBLIC_CONVEX_URL", "").strip():
            return {}
        return {"EXPO_PUBLIC_CONVEX_URL": self.workspace.deployment_url() or None}
