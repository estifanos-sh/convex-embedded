import os
from pathlib import Path
import shutil
import sys
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import ToolError
from tool.mobile.prepare import JAVA_HOMES
from tool.mobile.sdk import Sdk

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

type Missing = tuple[str, str]


class Preflight:
    """Each unmet prerequisite of the mobile builds, as what is missing and the fix."""

    XCODE_APPS: ClassVar[tuple[Path, ...]] = (
        Path("/Applications/Xcode.app"),
        Path("/Applications/Xcode-beta.app"),
    )
    SDK_MANAGERS: ClassVar[tuple[str, ...]] = (
        "cmdline-tools/latest/bin",
        "cmdline-tools/bin",
        "tools/bin",
    )

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell
        self.sdk = Sdk(workspace)

    def prerequisites(self) -> list[Missing]:
        return [
            *self.targets(),
            *self.xcode(),
            *self.pods(),
            *self.jdk(),
            *self.ndk(),
            *self.cargo_ndk(),
        ]

    def targets(self) -> list[Missing]:
        try:
            installed = self.shell.read("rustup", "target", "list", "--installed").split()
        except ToolError, OSError:
            return [
                (
                    (
                        "rustup could not list its installed targets, so the pinned targets are "
                        "unverified."
                    ),
                    "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
                ),
            ]
        absent = [target for target in self.sdk.pinned_targets() if target not in installed]
        if not absent:
            return []
        return [
            (
                (
                    f"Rust targets {', '.join(absent)}, pinned in rust-toolchain.toml, are not "
                    "installed."
                ),
                f"rustup target add {' '.join(absent)}",
            ),
        ]

    def xcode(self) -> list[Missing]:
        if sys.platform != "darwin" or self.shell.succeeds(
            "xcrun",
            "--sdk",
            "iphoneos",
            "--show-sdk-path",
        ):
            return []
        app = next((path for path in self.XCODE_APPS if path.exists()), None)
        developer = f"{app or self.XCODE_APPS[0]}/Contents/Developer"
        what = (
            "The iphoneos SDK is not reachable from the active developer directory."
            if app
            else (
                "Xcode is not installed, and the Command Line Tools carry no iphoneos SDK. "
                "Install Xcode."
            )
        )
        return [(what, f"sudo xcode-select -s {developer}")]

    def pods(self) -> list[Missing]:
        if sys.platform != "darwin" or shutil.which("pod") is not None:
            return []
        return [
            (
                "CocoaPods (`pod`), which installs the iOS app's pods, is not on PATH.",
                "brew install cocoapods",
            ),
        ]

    def jdk(self) -> list[Missing]:
        if os.environ.get("JAVA_HOME") or any(Path(home).exists() for home in JAVA_HOMES):
            return []
        return [
            (
                (
                    "No JDK 17 was found (JAVA_HOME or Homebrew's openjdk@17); the Android "
                    "Gradle build refuses a newer system JDK."
                ),
                "brew install openjdk@17",
            ),
        ]

    def ndk(self) -> list[Missing]:
        try:
            self.sdk.verify_ndk(self.sdk.android_ndk())
        except ToolError as failure:
            missing: list[Missing] = []
            sdk = self.sdk.android_sdk()
            if sdk is None:
                missing.append(
                    (
                        (
                            "No Android SDK was found (ANDROID_HOME, ANDROID_SDK_ROOT, Android "
                            "Studio, or the Homebrew command-line tools)."
                        ),
                        "brew install --cask android-commandlinetools",
                    ),
                )
            manager = next(
                (
                    sdk / directory / "sdkmanager"
                    for directory in self.SDK_MANAGERS
                    if sdk is not None and (sdk / directory / "sdkmanager").exists()
                ),
                "sdkmanager",
            )
            missing.append((str(failure), f'{manager} --install "ndk;{Sdk.ANDROID_NDK_VERSION}"'))
            return missing
        return []

    def cargo_ndk(self) -> list[Missing]:
        try:
            self.sdk.verify_cargo_ndk(self.shell)
        except ToolError as failure:
            return [
                (
                    str(failure),
                    f"cargo install cargo-ndk --version {Sdk.CARGO_NDK_VERSION} --locked --force",
                ),
            ]
        return []

    def report(self) -> None:
        """Print every unmet prerequisite with its fix; install or change nothing."""
        missing = self.prerequisites()
        if not missing:
            self.shell.output.result(
                "Mobile toolchain ready: every prerequisite the iOS and Android builds pin is "
                "present.",
            )
            return
        lines = [
            (
                f"Mobile toolchain preflight found {len(missing)} unmet prerequisite(s). "
                "Nothing was installed or changed; each fix below is yours to run:"
            ),
            "",
        ]
        for index, (what, fix) in enumerate(missing, 1):
            lines += [f"  {index}. {what}", f"     {fix}", ""]
        lines.append("Re-run `uv run tool setup --mobile` to check them again.")
        self.shell.output.warning("\n".join(lines))
