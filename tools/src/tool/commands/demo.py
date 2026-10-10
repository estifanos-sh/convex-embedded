from enum import StrEnum
import os
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import MissingError
from tool.mobile.jdk import Jdk
from tool.mobile.sdk import Sdk

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Env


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


class Platform(StrEnum):
    IOS = "ios"
    ANDROID = "android"


class Demo(Command):
    name = "demo"
    summary = "Run, build, export or deploy the browser and Expo demos."
    panel = "Ship"
    examples = (
        ("tool demo dev", "the browser demo's dev server"),
        ("tool demo dev expo --optimized", "the Expo demo, optimized bundle"),
        ("tool demo ios", "the Expo demo on iOS"),
        ("tool demo ios --optimized", "a release build on iOS"),
        ("tool demo export expo", "the iOS and Android bundles"),
        ("tool demo build expo ios", "compile the Expo demo for the simulator, run nothing"),
        ("tool demo convex", "convex dev for demos/app"),
    )

    BROWSER: ClassVar[str] = "demos/browser/vite"
    EXPO: ClassVar[str] = "demos/expo"
    DIST: ClassVar[str] = "demos/browser/vite/dist"
    PLATFORMS: ClassVar[tuple[str, ...]] = ("ios", "android")

    @Command.line
    def run(
        self,
        action: Annotated[
            Action,
            typer.Argument(
                metavar="ACTION",
                help=(
                    "browser: dev, build, preview, upload, deploy; expo: dev, ios, android, "
                    "export (the iOS and Android bundles), build (compile the native apps, run "
                    "nothing); convex: `convex dev` for demos/app."
                ),
            ),
        ],
        demo: Annotated[
            App | None,
            typer.Argument(
                metavar="DEMO",
                help="browser or expo; ios, android and export imply expo, the rest browser.",
                show_default=False,
            ),
        ] = None,
        platform: Annotated[
            Platform | None,
            typer.Argument(
                metavar="PLATFORM",
                help="expo build: ios or android; both when omitted.",
                show_default=False,
            ),
        ] = None,
        *,
        optimized: Annotated[
            bool,
            typer.Option(help="expo dev: the optimized bundle; ios, android: a release build."),
        ] = False,
    ) -> None:
        demo = demo or (
            App.EXPO if action in {Action.IOS, Action.ANDROID, Action.EXPORT} else App.BROWSER
        )
        if action == Action.CONVEX:
            self.package()
            self.shell.run(self.workspace.vp, "exec", "convex", "dev", tty=True)
        elif demo == App.EXPO and action == Action.BUILD:
            self.package()
            for target in (platform,) if platform else tuple(Platform):
                self.compile(target)
        elif demo == App.EXPO:
            self.native(action, optimized=optimized)
        else:
            self.web(action)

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
                # A release build embeds its bundle, so it runs without Metro.
                release = (
                    ("--configuration", "Release")
                    if action == Action.IOS
                    else ("--variant", "release")
                )
                served = release if optimized else ("--no-bundler",)
                Build(self.workspace, self.shell, self.output).mobile(
                    action,
                    prepare=True,
                    dry_run=False,
                )
                java = Jdk(self.shell).env if action == Action.ANDROID else {}
                self.expo(f"run:{action}", *served, env=java)
            case Action.EXPORT:
                self.export()
            case _:
                raise MissingError(what=f"a {action} action for the expo demo")

    def compile(self, platform: Platform) -> None:
        """Compile the Expo demo's native app, the module and library inside it, as a debug build.

        Nothing runs: no Metro, no simulator, no device. A debug build leaves its bundle to Metro,
        so compiling it needs none. iOS builds for the simulator, unsigned.
        """
        Build(self.workspace, self.shell, self.output).mobile(
            platform,
            prepare=True,
            dry_run=False,
        )
        self.expo("prebuild", "--platform", platform, "--no-install")
        project = self.workspace.root / self.EXPO / platform
        if platform == Platform.IOS:
            self.shell.run("pod", "install", cwd=project)
            workspace = next(project.glob("*.xcworkspace"))
            self.shell.run(
                "xcodebuild",
                "-workspace",
                workspace.name,
                "-scheme",
                workspace.stem,
                "-configuration",
                "Debug",
                "-sdk",
                "iphonesimulator",
                "-destination",
                "generic/platform=iOS Simulator",
                "-derivedDataPath",
                str(self.workspace.target_dir / "tool/demo/ios"),
                "CODE_SIGNING_ALLOWED=NO",
                "build",
                cwd=project,
            )
            return
        sdk = Sdk(self.workspace).android_sdk()
        if sdk is None:
            raise MissingError(what="an Android SDK", fix="uv run tool setup --mobile")
        self.shell.run(
            str(project / "gradlew"),
            "assembleDebug",
            "--no-daemon",
            cwd=project,
            env={**Jdk(self.shell).env, "ANDROID_HOME": str(sdk)},
        )

    @property
    def browser(self) -> Path:
        return self.workspace.root / self.BROWSER

    def build(self) -> None:
        """Build the browser demo's bundle into `demos/browser/vite/dist`."""
        self.package()
        self.bundle()

    def bundle(self) -> None:
        """Bundle the browser demo against the package's `dist` as it is."""
        self.shell.run(self.workspace.vp, "build", cwd=self.browser)

    def export(self) -> None:
        """Bundle the Expo demo for iOS and Android into `demos/expo/dist/<platform>`.

        Metro reads the package's `dist`, so it is built first.
        """
        self.package()
        for platform in self.PLATFORMS:
            self.expo("export", "--platform", platform, "--output-dir", f"dist/{platform}")

    def expo(self, *args: str, tty: bool = False, env: Env | None = None) -> None:
        self.shell.run(
            self.workspace.vp,
            "exec",
            "expo",
            *args,
            cwd=self.workspace.root / self.EXPO,
            env={**self.deployment(), **(env or {})},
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
