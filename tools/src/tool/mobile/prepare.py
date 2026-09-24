"""Install the pinned toolchain a mobile build needs on a bare machine (an EAS or CI builder)."""

import hashlib
import os
from pathlib import Path
import platform
import re
import shlex
import sys
import tempfile
from types import MappingProxyType
from typing import TYPE_CHECKING
import urllib.request

from tool.core.error import FailureError, MismatchError, MissingError, RefusalError, ToolError
from tool.core.shell import Shell
from tool.mobile.sdk import Sdk

if TYPE_CHECKING:
    from tool.core.workspace import Workspace

RUSTUP_VERSION = "1.28.2"
RUSTUP_INSTALLERS = MappingProxyType(
    {
        "aarch64-apple-darwin": "20ef5516c31b1ac2290084199ba77dbbcaa1406c45c1d978ca68558ef5964ef5",
        "x86_64-apple-darwin": "9c331076f62b4d0edeae63d9d1c9442d5fe39b37b05025ec8d41c5ed35486496",
        "x86_64-unknown-linux-gnu": (
            "20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c"
        ),
    },
)
ANDROID_TARGETS = MappingProxyType(
    {
        "arm64-v8a": "aarch64-linux-android",
        "armeabi-v7a": "armv7-linux-androideabi",
        "x86": "i686-linux-android",
        "x86_64": "x86_64-linux-android",
    },
)
JAVA_HOMES = (
    "/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
    "/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home",
)


class Toolchain:
    """Prepares rustup, the pinned channel and targets, and for Android cargo-ndk, Java and the NDK.

    `dry_run` prints every command instead of running it.
    """

    def __init__(self, workspace: Workspace, shell: Shell, *, dry_run: bool) -> None:
        self.workspace = workspace
        self.sdk = Sdk(workspace)
        self.dry_run = dry_run
        self.env = dict(shell.env)
        self.shell = shell

    def current(self) -> Shell:
        return Shell(self.shell.cwd, self.env, self.shell.log, output=self.shell.output)

    def run(self, *args: str) -> None:
        self.shell.output.result(f"+ {shlex.join(args)}")
        if not self.dry_run:
            self.current().run(*args)

    def read(self, *args: str) -> str:
        if self.dry_run:
            return ""
        try:
            return self.current().read(*args)
        except ToolError, OSError:
            return ""

    def _path(self, *directories: str) -> None:
        self.env["PATH"] = os.pathsep.join([*directories, self.env.get("PATH", "")])

    def prepare(self, target: str) -> Shell:
        self._rustup()
        toolchain = (self.workspace.root / "rust-toolchain.toml").read_text()
        channel = re.search(r'channel\s*=\s*"([^"]+)"', toolchain)
        components = re.search(r"components\s*=\s*\[([^\]]+)\]", toolchain)
        if channel is None or components is None:
            raise MissingError(what="a channel or components in rust-toolchain.toml")
        slices = (
            self.sdk.slices(Sdk.IOS_TRIPLES)
            if target == "ios"
            else [ANDROID_TARGETS[abi] for abi in self.sdk.slices(Sdk.ANDROID_ABIS)]
        )
        component_flags = [
            flag
            for value in re.findall(r'"([^"]+)"', components.group(1))
            for flag in ("--component", value)
        ]
        self.run(
            "rustup",
            "toolchain",
            "install",
            channel.group(1),
            "--profile",
            "minimal",
            *component_flags,
        )
        self.run("rustup", "target", "add", "--toolchain", channel.group(1), *slices)
        if target == "android":
            self._android(channel.group(1))
        return self.current()

    def _rustup(self) -> None:
        cargo_home = self.env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
        self.env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
        self._path(str(Path(cargo_home) / "bin"))
        if self.read("rustup", "--version").strip():
            return
        host = {
            ("darwin", "arm64"): "aarch64-apple-darwin",
            ("darwin", "x86_64"): "x86_64-apple-darwin",
            ("linux", "x86_64"): "x86_64-unknown-linux-gnu",
        }.get((sys.platform, platform.machine()))
        if host is None:
            action = f"bootstrap rustup {RUSTUP_VERSION} on {sys.platform} {platform.machine()}"
            reason = "it supports only macOS arm64, macOS x64 and Linux x64"
            raise RefusalError(action=action, reason=reason)
        url = f"https://static.rust-lang.org/rustup/archive/{RUSTUP_VERSION}/{host}/rustup-init"
        self.shell.output.result(f"+ curl {url}")
        if self.dry_run:
            return
        with tempfile.TemporaryDirectory(prefix="convex-embedded-rustup-") as scratch:
            installer = Path(scratch) / "rustup-init"
            with urllib.request.urlopen(url, timeout=120) as response:
                installer.write_bytes(response.read())
            digest = hashlib.sha256(installer.read_bytes()).hexdigest()
            if digest != RUSTUP_INSTALLERS[host]:
                what = "the rustup installer's SHA-256"
                raise MismatchError(what=what, expected=RUSTUP_INSTALLERS[host], found=digest)
            installer.chmod(0o755)
            self.run(
                str(installer),
                "-y",
                "--profile",
                "minimal",
                "--default-toolchain",
                "none",
                "--no-modify-path",
            )

    def _android(self, channel: str) -> None:
        if "JAVA_HOME" not in self.env:
            home = next((path for path in JAVA_HOMES if Path(path).exists()), None)
            if home is not None:
                self.env["JAVA_HOME"] = home
                self._path(str(Path(home) / "bin"))
        if Sdk.CARGO_NDK_VERSION not in self.read("cargo", "ndk", "--version"):
            self.run(
                "cargo",
                f"+{channel}",
                "install",
                "cargo-ndk",
                "--version",
                Sdk.CARGO_NDK_VERSION,
                "--locked",
                "--force",
            )
        sdk = self.sdk.android_sdk()
        if sdk is not None:
            self.env["ANDROID_HOME"] = self.env["ANDROID_SDK_ROOT"] = str(sdk)
        configured = self.env.get("ANDROID_NDK_HOME") or self.env.get("ANDROID_NDK_ROOT")
        pinned = sdk / "ndk" / Sdk.ANDROID_NDK_VERSION if sdk else None
        found = next(
            (
                path
                for path in (Path(configured) if configured else None, pinned)
                if self.sdk.pinned(path)
            ),
            None,
        )
        if found is not None:
            self.env["ANDROID_NDK_HOME"] = self.env["ANDROID_NDK_ROOT"] = str(found)
            return
        if sdk is None or pinned is None:
            if self.dry_run:
                self.shell.output.result(f"+ sdkmanager 'ndk;{Sdk.ANDROID_NDK_VERSION}'")
                return
            raise MissingError(
                what="the Android SDK",
                fix="point ANDROID_HOME or ANDROID_SDK_ROOT at it",
            )
        tools = sdk / "cmdline-tools"
        if tools.exists():
            self._path(
                *(str(entry / "bin") for entry in tools.iterdir() if (entry / "bin").exists()),
            )
        self.run("sdkmanager", "--install", f"ndk;{Sdk.ANDROID_NDK_VERSION}")
        if not self.dry_run and not self.sdk.pinned(pinned):
            what = f"installing Android NDK {Sdk.ANDROID_NDK_VERSION}"
            raise FailureError(what=what, detail=f"it is not at {pinned}")
        self.env["ANDROID_NDK_HOME"] = self.env["ANDROID_NDK_ROOT"] = str(pinned)
