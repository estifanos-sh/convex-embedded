import json
import os
from pathlib import Path
import shutil
from typing import TYPE_CHECKING

from tool.core.error import MissingError
from tool.mobile.sdk import Sdk

if TYPE_CHECKING:
    from tool.core.shell import Env, Shell
    from tool.core.workspace import Workspace


class Expo:
    """A throwaway Expo app linking the package, compiled for one platform."""

    NAME = "EmbeddedNativeCompile"
    SLUG = "embedded-native-compile"
    BUNDLE = "dev.convex.embeddedcompile"
    APP = Path(__file__).with_name("expo-app") / "App.js"
    JAVA_HOMES = (
        "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
        "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    )
    PROVIDER = ("import ConvexEmbeddedNative", "ConvexEmbeddedNativeModule.self")
    SYMBOLS = frozenset({"cem_bridge_contract_id", "cem_wire_contract_id"})

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def compile(self, platform: str) -> None:
        with self.workspace.temporary("convex-embedded-expo-") as scratch:
            work = Path(scratch)
            self.scaffold(work)
            self.shell.run("pnpm", "install", "--ignore-workspace", cwd=work)
            self.shell.run(
                "pnpm",
                "exec",
                "expo",
                "prebuild",
                "--platform",
                platform,
                "--no-install",
                cwd=work,
            )
            if platform == "ios":
                self.ios(work / "ios")
            else:
                self.android(work / "android")

    def scaffold(self, work: Path) -> None:
        manifest = {
            "name": self.SLUG,
            "private": True,
            "version": "0.0.0",
            "packageManager": "pnpm@11.5.2",
            "dependencies": {
                "@estifanos-sh/convex-embedded": f"link:{self.workspace.package}",
                "expo": "~54.0.34",
                "expo-crypto": "~15.0.9",
                "react": "19.1.0",
                "react-native": "0.81.5",
            },
        }
        app = {
            "expo": {
                "name": self.NAME,
                "slug": self.SLUG,
                "version": "0.0.0",
                "ios": {"bundleIdentifier": self.BUNDLE},
                "android": {"package": self.BUNDLE},
            },
        }
        (work / "package.json").write_text(json.dumps(manifest, indent=2) + "\n")
        (work / "app.json").write_text(json.dumps(app, indent=2) + "\n")
        shutil.copyfile(self.APP, work / "App.js")

    def ios(self, ios: Path) -> None:
        name = self.NAME
        self.shell.run("pod", "install", cwd=ios, env={"RCT_NEW_ARCH_ENABLED": "1"})
        provider = (
            ios / "Pods/Target Support Files" / f"Pods-{name}" / "ExpoModulesProvider.swift"
        ).read_text()
        for expected in self.PROVIDER:
            if expected not in provider:
                raise MissingError(what=f"{expected} in the Expo autolinking provider")
        derived = ios.parent / "derived"
        self.shell.run(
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
            for line in self.shell.read("xcrun", "nm", "-gUj", binary, cwd=ios).splitlines()
        }
        if not symbols >= self.SYMBOLS:
            raise MissingError(
                what="Convex Embedded native storage symbols in the compiled Expo app",
            )

    def android(self, android: Path) -> None:
        jdk = os.environ.get("JAVA_HOME") or next(
            (path for path in self.JAVA_HOMES if Path(path).exists()),
            None,
        )
        sdk = Sdk(self.workspace)
        home = sdk.android_sdk()
        env: Env = {
            **({"JAVA_HOME": jdk} if jdk else {}),
            **({"ANDROID_HOME": str(home), "ANDROID_SDK_ROOT": str(home)} if home else {}),
        }
        abis = ",".join(sdk.slices(Sdk.ANDROID_ABIS))
        # The app is scaffolded fresh every run, so Gradle reuses task output only through its build
        # cache in the user home.
        self.shell.run(
            android / "gradlew",
            ":app:assembleDebug",
            f"-PreactNativeArchitectures={abis}",
            "--no-daemon",
            "--build-cache",
            cwd=android,
            env=env,
        )
