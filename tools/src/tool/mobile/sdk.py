from pathlib import Path
import re
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import InvalidError, MismatchError, MissingError, ToolError

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Sdk:
    """The pinned mobile toolchain: the slices a build makes, and the Android SDK and NDK."""

    ANDROID_NDK_VERSION: ClassVar[str] = "28.1.13356709"
    CARGO_NDK_VERSION: ClassVar[str] = "4.1.2"
    IOS_DEPLOYMENT_TARGET: ClassVar[str] = "15.1"
    IOS_TRIPLES: ClassVar[tuple[str, ...]] = ("aarch64-apple-ios", "aarch64-apple-ios-sim")
    ANDROID_ABIS: ClassVar[tuple[str, ...]] = ("arm64-v8a", "armeabi-v7a", "x86", "x86_64")

    def __init__(self, workspace: Workspace) -> None:
        self.workspace = workspace

    def slices[T: str](self, every: tuple[T, ...]) -> list[T]:
        """Return the slices `CONVEX_EMBEDDED_MOBILE_SLICES` selects from `every`, else all."""
        requested = self.workspace.value("CONVEX_EMBEDDED_MOBILE_SLICES")
        if not requested:
            return list(every)
        selected = [part.strip() for part in requested.split(",")]
        chosen = [value for value in every if value in selected]
        if len(chosen) != len(selected):
            expected = f"distinct slices from {', '.join(every)}"
            raise InvalidError(
                what="CONVEX_EMBEDDED_MOBILE_SLICES",
                expected=expected,
                received=requested,
            )
        return chosen

    def android_sdk_candidates(self) -> list[Path]:
        configured = self.workspace.value("ANDROID_HOME") or self.workspace.value(
            "ANDROID_SDK_ROOT",
        )
        return [
            *([Path(configured)] if configured else []),
            Path.home() / "Library/Android/sdk",
            Path.home() / "Android/Sdk",
            Path("/opt/homebrew/share/android-commandlinetools"),
            Path("/usr/local/share/android-commandlinetools"),
        ]

    def android_sdk(self) -> Path | None:
        """Return the SDK holding the pinned NDK, else one with command-line tools, else any."""
        candidates = self.android_sdk_candidates()
        for test in (
            lambda sdk: (sdk / "ndk" / self.ANDROID_NDK_VERSION / "source.properties").exists(),
            lambda sdk: (sdk / "cmdline-tools").exists(),
            Path.exists,
        ):
            found = next((sdk for sdk in candidates if test(sdk)), None)
            if found is not None:
                return found
        return None

    def android_ndk(self) -> Path:
        configured = self.workspace.value("ANDROID_NDK_HOME") or self.workspace.value(
            "ANDROID_NDK_ROOT",
        )
        if configured:
            return Path(configured)
        for sdk in self.android_sdk_candidates():
            candidate = sdk / "ndk" / self.ANDROID_NDK_VERSION
            if (candidate / "source.properties").exists():
                return candidate
        fix = "set ANDROID_NDK_HOME, or install the pinned NDK under ANDROID_HOME/ANDROID_SDK_ROOT"
        raise MissingError(what=f"Android NDK {self.ANDROID_NDK_VERSION}", fix=fix)

    def verify_cargo_ndk(self, shell: Shell) -> None:
        try:
            version = shell.read("cargo", "ndk", "--version")
        except ToolError, OSError:
            raise MissingError(what=f"cargo-ndk {self.CARGO_NDK_VERSION}") from None
        if self.CARGO_NDK_VERSION not in version:
            raise MismatchError(
                what="cargo-ndk",
                expected=self.CARGO_NDK_VERSION,
                found=version.strip(),
            )

    def verify_ndk(self, ndk: Path) -> None:
        properties = ndk / "source.properties"
        if not properties.exists():
            expected = f"Android NDK {self.ANDROID_NDK_VERSION}"
            raise MismatchError(what=str(ndk), expected=expected, found="not an NDK")
        revision = re.search(r"Pkg\.Revision\s*=\s*(\S+)", properties.read_text())
        if revision is None or revision.group(1) != self.ANDROID_NDK_VERSION:
            found = revision.group(1) if revision else "an unknown revision"
            raise MismatchError(
                what=f"the NDK at {ndk}",
                expected=self.ANDROID_NDK_VERSION,
                found=found,
            )

    def pinned(self, ndk: Path | None) -> bool:
        """Return whether `ndk` is the pinned NDK revision."""
        properties = ndk / "source.properties" if ndk else None
        return bool(
            properties
            and properties.exists()
            and f"Pkg.Revision = {self.ANDROID_NDK_VERSION}" in properties.read_text(),
        )

    def pinned_targets(self) -> list[str]:
        toolchain = (self.workspace.root / "rust-toolchain.toml").read_text()
        declared = re.search(r"targets\s*=\s*\[([^\]]*)\]", toolchain)
        targets = re.findall(r'"([^"]+)"', declared.group(1) if declared else "")
        return [target for target in targets if "-apple-ios" in target or "-android" in target]
