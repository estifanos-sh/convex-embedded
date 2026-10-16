from enum import StrEnum
import json
import os
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.bench.linear import Linear
from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import FailureError, MissingError
from tool.mobile.emulator import Emulator
from tool.mobile.jdk import Jdk
from tool.mobile.sdk import Sdk
from tool.mobile.simulator import Simulator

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
    DIAGNOSE = "diagnose"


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
        ("tool demo diagnose expo ios", "the bench's field and file workloads on a simulator"),
        ("tool demo diagnose expo android", "the same workloads on an Android emulator"),
        ("tool demo convex", "convex dev for demos/app"),
    )

    BROWSER: ClassVar[str] = "demos/browser/vite"
    EXPO: ClassVar[str] = "demos/expo"
    DIST: ClassVar[str] = "demos/browser/vite/dist"
    PLATFORMS: ClassVar[tuple[str, ...]] = ("ios", "android")
    BUNDLE: ClassVar[str] = "dev.convex.embedded.demo"
    SIZES: ClassVar[tuple[str, ...]] = (
        "EMBEDDED_LINEAR_KEYSTROKES",
        "EMBEDDED_LINEAR_ITEMS",
        "EMBEDDED_LINEAR_FILE_BYTES",
        "EMBEDDED_LINEAR_FILE_READS",
        "EMBEDDED_LINEAR_PAGES",
    )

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
                    "nothing), diagnose (the bench's field and file workloads on a simulator or "
                    "emulator, each row with the app's memory); convex: `convex dev` for "
                    "demos/app."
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
                help="expo build: ios or android, both when omitted; diagnose: ios or android.",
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
        elif action == Action.DIAGNOSE:
            self.diagnose(platform or Platform.IOS)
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
                if action == Action.ANDROID:
                    self.expo(f"run:{action}", *served, env=Jdk(self.shell).env)
                    return
                # The app stays running after the command, so its simulator is left booted.
                simulator = Simulator.open(self.shell, self.workspace, "demo ios")
                try:
                    self.expo(f"run:{action}", *served, "--device", simulator.udid)
                finally:
                    simulator.lock.close()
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
        sdk = self.android_sdk()
        self.shell.run(
            str(project / "gradlew"),
            "assembleDebug",
            "--no-daemon",
            cwd=project,
            env={**Jdk(self.shell).env, "ANDROID_HOME": str(sdk)},
        )

    def diagnose(self, platform: Platform) -> None:
        """Run the bench's field and file workloads in the demo's native app on a simulator.

        The app is a Release build of the demo's native project with the diagnostics entry
        (`diagnostics/index.tsx`) bundled over the bench's application, so it runs without Metro.
        It logs a row per workload with the app's memory as the Expo module's diagnostics read it;
        the rows are written as `linear.<platform>.json` beside the bench's reports and shown.
        iOS runs on the checkout's own simulator (`Simulator`), held for the run and shut down
        after it when the run booted it; an app silent past the hang guard fails the run, naming
        what it waited for. The emulator is booted for the run only when none was.
        """
        rows, errors = self.device(platform)
        report = self.workspace.scratch / f"bench/linear.{platform}.json"
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(json.dumps({"browser": str(platform), "rows": rows}, indent=2))
        shown = Linear.open(report)
        if shown is None:
            raise FailureError(what="the diagnostics run", detail="it logged no rows")
        self.output.table(shown.table())
        memory = shown.memory()
        if memory is not None:
            self.output.table(memory)
        self.output.result(str(report))
        if errors:
            raise FailureError(what="the diagnostics run", detail="\n".join(errors))

    def device(self, platform: Platform) -> tuple[list[object], list[str]]:
        """Build the diagnostics app, run it on a simulator or emulator, and return what it logs."""
        if platform == Platform.ANDROID:
            apk = self.diagnostics_android()
            emulator = Emulator.open(self.shell, self.android_sdk(), self.shell.fresh("emulator"))
            try:
                return emulator.diagnose(apk, self.BUNDLE, self.shell.fresh("logcat"))
            finally:
                emulator.close()
        app = self.diagnostics(platform)
        simulator = Simulator.open(self.shell, self.workspace, "diagnose")
        try:
            return simulator.diagnose(app, self.BUNDLE, self.shell.fresh("simulator-log"))
        finally:
            simulator.close()

    def diagnostics(self, platform: Platform) -> Path:
        """Build the diagnostics app: the demo's native project, Release, over the bench's app."""
        self.package()
        Build(self.workspace, self.shell, self.output).mobile(
            platform,
            prepare=True,
            dry_run=False,
        )
        self.expo("prebuild", "--platform", platform, "--no-install")
        project = self.workspace.root / self.EXPO / platform
        self.shell.run("pod", "install", cwd=project, env={"CONVEX_EMBEDDED_DIAGNOSTICS": "1"})
        workspace = next(project.glob("*.xcworkspace"))
        derived = self.workspace.target_dir / "tool/demo/ios-diagnostics"
        self.shell.run(
            "xcodebuild",
            "-workspace",
            workspace.name,
            "-scheme",
            workspace.stem,
            "-configuration",
            "Release",
            "-sdk",
            "iphonesimulator",
            "-destination",
            "generic/platform=iOS Simulator",
            "-derivedDataPath",
            str(derived),
            "CODE_SIGNING_ALLOWED=NO",
            "build",
            cwd=project,
            env={
                "CONVEX_EMBEDDED_DIAGNOSTICS": "1",
                "ENTRY_FILE": str(self.workspace.root / self.EXPO / "diagnostics/index.tsx"),
                **self.sizes(),
            },
        )
        return derived / "Build/Products/Release-iphonesimulator" / f"{workspace.stem}.app"

    def diagnostics_android(self) -> Path:
        """Build the diagnostics app for Android: the demo's project, release, over the bench's app.

        React Native's Gradle plugin bundles `ENTRY_FILE`, relative to the app, over the entry the
        project names; only the emulator's ABI is built.
        """
        self.package()
        Build(self.workspace, self.shell, self.output).mobile(
            Platform.ANDROID,
            prepare=True,
            dry_run=False,
        )
        self.expo("prebuild", "--platform", "android", "--no-install")
        project = self.workspace.root / self.EXPO / "android"
        self.shell.run(
            str(project / "gradlew"),
            "assembleRelease",
            "--no-daemon",
            "-PreactNativeArchitectures=arm64-v8a",
            cwd=project,
            env={
                **Jdk(self.shell).env,
                **self.deployment(),
                "ANDROID_HOME": str(self.android_sdk()),
                "CONVEX_EMBEDDED_DIAGNOSTICS": "1",
                "ENTRY_FILE": "diagnostics/index.tsx",
                **self.sizes(),
            },
        )
        return project / "app/build/outputs/apk/release/app-release.apk"

    def sizes(self) -> dict[str, str]:
        """Return the bench's workload sizes as the public variables the bundle inlines."""
        return {
            f"EXPO_PUBLIC_{name}": os.environ[name]
            for name in self.SIZES
            if os.environ.get(name, "").strip()
        }

    def android_sdk(self) -> Path:
        sdk = Sdk(self.workspace).android_sdk()
        if sdk is None:
            raise MissingError(what="an Android SDK", fix="uv run tool setup --mobile")
        return sdk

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
