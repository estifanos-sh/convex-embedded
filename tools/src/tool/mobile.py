"""The iOS XCFramework and Android shared libraries of `crates/mobile`, and their toolchain."""

import json
import re
import shutil
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

ANDROID_NDK_VERSION = "28.1.13356709"
CARGO_NDK_VERSION = "3.5.4"
IOS_DEPLOYMENT_TARGET = "15.1"
IOS_TRIPLES = ("aarch64-apple-ios", "aarch64-apple-ios-sim")
ANDROID_ABIS = ("arm64-v8a", "armeabi-v7a", "x86", "x86_64")
ANDROID_MACHINES = {
    "arm64-v8a": "AArch64",
    "armeabi-v7a": "ARM",
    "x86": "Intel 80386",
    "x86_64": "Advanced Micro Devices X86-64",
}
XCODE_APPS = (Path("/Applications/Xcode.app"), Path("/Applications/Xcode-beta.app"))
C_SYMBOLS = (
    "cem_bridge_contract_id",
    "cem_storage_binding_contract_id",
    "cem_wire_contract_id",
    "cem_open_path",
    "cem_request",
    "cem_clock_read_value",
    "cem_close",
    "cem_buffer_free",
)
JNI_SYMBOLS = tuple(
    f"Java_dev_convex_embedded_mobile_Native_{name}"
    for name in (
        "bridgeContractId",
        "storageBindingContractId",
        "wireContractId",
        "open",
        "call",
        "clockRead",
        "close",
    )
)
LIBRARY = "libconvex_embedded_mobile"


def slices[T: str](workspace: Workspace, all_slices: tuple[T, ...]) -> list[T]:
    requested = workspace.value("CONVEX_EMBEDDED_MOBILE_SLICES")
    if not requested:
        return list(all_slices)
    selected = [part.strip() for part in requested.split(",")]
    chosen = [value for value in all_slices if value in selected]
    if len(chosen) != len(selected):
        raise Failure(
            f"CONVEX_EMBEDDED_MOBILE_SLICES must name distinct slices from {', '.join(all_slices)}; "
            f"received {requested}"
        )
    return chosen


@dataclass(frozen=True)
class AppleSlice:
    triple: str

    @property
    def variant(self) -> str | None:
        return None if self.triple == "aarch64-apple-ios" else "simulator"

    @property
    def identifier(self) -> str:
        return f"ios-arm64{'-simulator' if self.variant else ''}"


def android_sdk_candidates(workspace: Workspace) -> list[Path]:
    configured = workspace.value("ANDROID_HOME") or workspace.value("ANDROID_SDK_ROOT")
    return [
        *([Path(configured)] if configured else []),
        Path.home() / "Library/Android/sdk",
        Path.home() / "Android/Sdk",
        Path("/opt/homebrew/share/android-commandlinetools"),
        Path("/usr/local/share/android-commandlinetools"),
    ]


def android_sdk(workspace: Workspace) -> Path | None:
    candidates = android_sdk_candidates(workspace)
    for test in (
        lambda sdk: (sdk / "ndk" / ANDROID_NDK_VERSION / "source.properties").exists(),
        lambda sdk: (sdk / "cmdline-tools").exists(),
        Path.exists,
    ):
        found = next((sdk for sdk in candidates if test(sdk)), None)
        if found is not None:
            return found
    return None


def android_ndk(workspace: Workspace) -> Path:
    configured = workspace.value("ANDROID_NDK_HOME") or workspace.value("ANDROID_NDK_ROOT")
    if configured:
        return Path(configured)
    for sdk in android_sdk_candidates(workspace):
        candidate = sdk / "ndk" / ANDROID_NDK_VERSION
        if (candidate / "source.properties").exists():
            return candidate
    raise Failure(
        f"Android NDK {ANDROID_NDK_VERSION} was not found. Set ANDROID_NDK_HOME, or install the "
        "pinned NDK under ANDROID_HOME/ANDROID_SDK_ROOT."
    )


def verify_cargo_ndk(shell: Shell) -> None:
    try:
        version = shell.read("cargo", "ndk", "--version")
    except Failure, OSError:
        raise Failure(f"cargo-ndk {CARGO_NDK_VERSION} is required; it is not installed.") from None
    if CARGO_NDK_VERSION not in version:
        raise Failure(f"cargo-ndk {CARGO_NDK_VERSION} is required; received {version.strip()}")


def verify_ndk(ndk: Path) -> None:
    properties = ndk / "source.properties"
    if not properties.exists():
        raise Failure(f"Android NDK {ANDROID_NDK_VERSION} is required; {ndk} is not an NDK.")
    revision = re.search(r"Pkg\.Revision\s*=\s*(\S+)", properties.read_text())
    if revision is None or revision.group(1) != ANDROID_NDK_VERSION:
        found = revision.group(1) if revision else "an unknown revision"
        raise Failure(f"Android NDK {ANDROID_NDK_VERSION} is required; {ndk} is {found}.")


def pinned_targets(workspace: Workspace) -> list[str]:
    toolchain = (workspace.root / "rust-toolchain.toml").read_text()
    declared = re.search(r"targets\s*=\s*\[([^\]]*)\]", toolchain)
    targets = re.findall(r'"([^"]+)"', declared.group(1) if declared else "")
    return [target for target in targets if "-apple-ios" in target or "-android" in target]


def prerequisites(workspace: Workspace, shell: Shell) -> list[tuple[str, str]]:
    """Each unmet prerequisite of the mobile builds, as (what is missing, the fix)."""
    missing: list[tuple[str, str]] = []
    try:
        installed = shell.read("rustup", "target", "list", "--installed").split()
        absent = [target for target in pinned_targets(workspace) if target not in installed]
        if absent:
            missing.append(
                (
                    f"Rust targets {', '.join(absent)}, pinned in rust-toolchain.toml, are not installed.",
                    f"rustup target add {' '.join(absent)}",
                )
            )
    except Failure, OSError:
        missing.append(
            (
                "rustup could not list its installed targets, so the pinned targets are unverified.",
                "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh",
            )
        )
    if sys.platform == "darwin" and not shell.succeeds(
        "xcrun", "--sdk", "iphoneos", "--show-sdk-path"
    ):
        app = next((path for path in XCODE_APPS if path.exists()), None)
        developer = f"{app or XCODE_APPS[0]}/Contents/Developer"
        missing.append(
            (
                "The iphoneos SDK is not reachable from the active developer directory."
                if app
                else "Xcode is not installed, and the Command Line Tools carry no iphoneos SDK. Install Xcode.",
                f"sudo xcode-select -s {developer}",
            )
        )
    try:
        verify_ndk(android_ndk(workspace))
    except Failure as failure:
        sdk = android_sdk(workspace)
        if sdk is None:
            missing.append(
                (
                    "No Android SDK was found (ANDROID_HOME, ANDROID_SDK_ROOT, Android Studio, or the "
                    "Homebrew command-line tools).",
                    "brew install --cask android-commandlinetools",
                )
            )
        manager = next(
            (
                sdk / directory / "sdkmanager"
                for directory in ("cmdline-tools/latest/bin", "cmdline-tools/bin", "tools/bin")
                if sdk is not None and (sdk / directory / "sdkmanager").exists()
            ),
            "sdkmanager",
        )
        missing.append((str(failure), f'{manager} --install "ndk;{ANDROID_NDK_VERSION}"'))
    try:
        verify_cargo_ndk(shell)
    except Failure as failure:
        missing.append(
            (
                str(failure),
                f"cargo install cargo-ndk --version {CARGO_NDK_VERSION} --locked --force",
            )
        )
    return missing


def report_toolchain(workspace: Workspace, shell: Shell) -> None:
    missing = prerequisites(workspace, shell)
    if not missing:
        print(
            "Mobile toolchain ready: every prerequisite the iOS and Android builds pin is present."
        )
        return
    lines = [
        f"Mobile toolchain preflight found {len(missing)} unmet prerequisite(s). Nothing was "
        "installed or changed; each fix below is yours to run:",
        "",
    ]
    for index, (what, fix) in enumerate(missing, 1):
        lines += [f"  {index}. {what}", f"     {fix}", ""]
    lines.append("Re-run `uv run tool setup --mobile` to check them again.")
    print("\n".join(lines), file=sys.stderr)


class Artifacts:
    """Builds and verifies the mobile libraries under `packages/embedded/native`."""

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.target_dir = workspace.target_dir
        self.shell = shell.with_env({"CARGO_TARGET_DIR": str(self.target_dir)})
        self.native = workspace.package / "native"
        self.header = workspace.root / "crates/mobile/include/convex_embedded_mobile.h"

    def apple_slices(self) -> list[AppleSlice]:
        return [AppleSlice(triple) for triple in slices(self.workspace, IOS_TRIPLES)]

    def ios(self) -> None:
        if sys.platform != "darwin":
            raise Failure("iOS XCFrameworks require Xcode on macOS")
        chosen = self.apple_slices()
        for entry in chosen:
            self.shell.run(
                "cargo",
                "build",
                "--package",
                "mobile",
                "--release",
                "--locked",
                "--target",
                entry.triple,
                env={"IPHONEOS_DEPLOYMENT_TARGET": IOS_DEPLOYMENT_TARGET},
            )
        work = self.target_dir / "mobile-xcframework"
        headers = work / "headers"
        destination = self.native / "apple/ConvexEmbedded.xcframework"
        shutil.rmtree(work, ignore_errors=True)
        shutil.rmtree(destination, ignore_errors=True)
        headers.mkdir(parents=True)
        shutil.copyfile(self.header, headers / "convex_embedded_mobile.h")
        (headers / "module.modulemap").write_text(
            'module ConvexEmbeddedMobile { header "convex_embedded_mobile.h" export * }\n'
        )
        libraries: list[str] = []
        for entry in chosen:
            library = self.target_dir / entry.triple / "release" / f"{LIBRARY}.a"
            _require(library)
            libraries += ["-library", str(library), "-headers", str(headers)]
        destination.parent.mkdir(parents=True, exist_ok=True)
        self.shell.run("xcodebuild", "-create-xcframework", *libraries, "-output", destination)
        self.verify_apple()

    def android(self) -> None:
        ndk = android_ndk(self.workspace)
        verify_cargo_ndk(self.shell)
        verify_ndk(ndk)
        abis = slices(self.workspace, ANDROID_ABIS)
        output = self.target_dir / "mobile-android"
        shutil.rmtree(output, ignore_errors=True)
        self.shell.run(
            "cargo",
            "ndk",
            "--platform",
            "24",
            *[arg for abi in abis for arg in ("--target", abi)],
            "--output-dir",
            output,
            "build",
            "--package",
            "mobile",
            "--release",
            "--locked",
            env={"ANDROID_NDK_HOME": str(ndk), "ANDROID_NDK_ROOT": str(ndk)},
        )
        for abi in abis:
            source = output / abi / f"{LIBRARY}.so"
            _require(source)
            destination = self.native / "android" / abi / f"{LIBRARY}.so"
            destination.parent.mkdir(parents=True, exist_ok=True)
            source.replace(destination)
        self.verify_android()

    def verify(self) -> None:
        self.verify_apple()
        self.verify_android()

    def verify_header(self) -> None:
        text = self.header.read_text()
        for symbol in C_SYMBOLS:
            if symbol not in text:
                raise Failure(f"mobile C header is missing {symbol}")

    def verify_apple(self) -> None:
        self.verify_header()
        framework = self.native / "apple/ConvexEmbedded.xcframework"
        if not framework.exists():
            raise Failure(f"missing mobile Apple artifact: {framework}")
        info = framework / "Info.plist"
        _require(info)
        expected = self.apple_slices()
        if sys.platform != "darwin":
            plist_text = info.read_text()
            for entry in expected:
                if entry.identifier not in plist_text:
                    raise Failure(f"Apple XCFramework is missing {entry.identifier}")
                self._apple_files(framework, entry.identifier, f"{LIBRARY}.a", "Headers")
            return
        plist = json.loads(self.shell.read("plutil", "-convert", "json", "-o", "-", info))
        libraries = plist.get("AvailableLibraries") or []
        if len(libraries) != len(expected):
            names = ", ".join(entry.identifier for entry in expected)
            raise Failure(f"Apple XCFramework must declare exactly these slices: {names}")
        for wanted in expected:
            entry = next(
                (item for item in libraries if item.get("LibraryIdentifier") == wanted.identifier),
                None,
            )
            if (
                entry is None
                or entry.get("SupportedPlatform") != "ios"
                or entry.get("SupportedPlatformVariant") != wanted.variant
                or ",".join(entry.get("SupportedArchitectures", [])) != "arm64"
                or entry.get("BinaryPath") != f"{LIBRARY}.a"
            ):
                raise Failure(f"Apple XCFramework has an invalid {wanted.identifier} declaration")
            library = self._apple_files(
                framework, wanted.identifier, entry["LibraryPath"], entry["HeadersPath"]
            )
            self._apple_symbols(library)

    def _apple_files(
        self, root: Path, identifier: str, library_path: str, headers_path: str
    ) -> Path:
        library = root / identifier / library_path
        headers = root / identifier / headers_path
        _require(library)
        self._contract_ids(library, identifier)
        header = headers / "convex_embedded_mobile.h"
        module_map = headers / "module.modulemap"
        _require(header)
        _require(module_map)
        if 'header "convex_embedded_mobile.h"' not in module_map.read_text():
            raise Failure(f"{identifier} has an invalid module map")
        text = header.read_text()
        for symbol in C_SYMBOLS:
            if symbol not in text:
                raise Failure(f"{identifier} packaged header is missing {symbol}")
        return library

    def _apple_symbols(self, library: Path) -> None:
        architecture = self.shell.read("xcrun", "lipo", "-archs", library).strip()
        if architecture != "arm64":
            raise Failure(f"{library} has unexpected architectures: {architecture}")
        with tempfile.TemporaryDirectory(prefix="convex-embedded-mobile-") as scratch:
            work = Path(scratch)
            members = [
                member
                for member in self.shell.read("xcrun", "ar", "-t", library).splitlines()
                if member.startswith("convex_embedded_mobile") and member.endswith(".o")
            ]
            if not members:
                raise Failure(f"{library} has no {architecture} object files")
            symbols = ""
            for member in members:
                self.shell.read("xcrun", "ar", "-x", library, member, cwd=work)
                symbols += self.shell.read("xcrun", "nm", "-gUj", work / member, cwd=work)
            _require_symbols(symbols, C_SYMBOLS, f"{library} ({architecture})")
        with tempfile.TemporaryDirectory(prefix="convex-embedded-deployment-") as scratch:
            work = Path(scratch)
            self.shell.read("xcrun", "ar", "-x", library, cwd=work)
            objects = sorted(work.glob("*.o"))
            if not objects:
                raise Failure(f"{library} has no object files")
            for start in range(0, len(objects), 64):
                _deployment_targets(
                    self.shell.read("xcrun", "otool", "-l", *objects[start : start + 64])
                )

    def verify_android(self) -> None:
        self.verify_header()
        readelf, nm = self._android_tool("llvm-readelf"), self._android_tool("llvm-nm")
        for abi in slices(self.workspace, ANDROID_ABIS):
            library = self.native / "android" / abi / f"{LIBRARY}.so"
            _require(library)
            self._contract_ids(library, abi)
            if ANDROID_MACHINES[abi] not in self.shell.read(readelf, "-hW", library):
                raise Failure(f"Android artifact has the wrong ABI: {abi}")
            alignments = [
                int(line.split()[-1], 16)
                for line in self.shell.read(readelf, "-lW", library).splitlines()
                if re.match(r"^\s*LOAD\s", line)
            ]
            if not alignments or any(alignment < 0x4000 for alignment in alignments):
                raise Failure(f"Android artifact is not 16 KiB page aligned: {abi}")
            symbols = self.shell.read(nm, "-D", "--defined-only", "--just-symbol-name", library)
            _require_symbols(symbols, JNI_SYMBOLS, abi)

    def _android_tool(self, name: str) -> str:
        try:
            ndk = android_ndk(self.workspace)
        except Failure:
            return "readelf" if name == "llvm-readelf" else "nm"
        prebuilt = ndk / "toolchains/llvm/prebuilt"
        hosts = [entry for entry in prebuilt.iterdir() if not entry.name.startswith(".")]
        if len(hosts) != 1:
            raise Failure(f"could not resolve {name} from the Android NDK")
        tool = hosts[0] / "bin" / name
        _require(tool)
        return str(tool)

    def _contract_ids(self, path: Path, name: str) -> None:
        data = path.read_bytes()
        for label, source, constant in (
            ("mobile bridge", "src/expo/contract.ts", "CURRENT_MOBILE_BRIDGE_CONTRACT_ID"),
            ("storage binding", "src/storage/contract.ts", "CURRENT_STORAGE_BINDING_CONTRACT_ID"),
            ("wire", "src/expo/contract.ts", "CURRENT_WIRE_CONTRACT_ID"),
        ):
            value = self.workspace.contract(source, constant)
            if value.encode() not in data:
                raise Failure(f"{name} does not embed the current {label} contract ID: {value}")


def _require(path: Path) -> None:
    if not path.exists() or path.stat().st_size == 0:
        raise Failure(f"missing or empty mobile artifact: {path}")


def _require_symbols(output: str, symbols: tuple[str, ...], name: str) -> None:
    exported = {line.strip().removeprefix("_") for line in output.splitlines() if line.strip()}
    for symbol in symbols:
        if symbol not in exported:
            raise Failure(f"{name} is missing native symbol {symbol}")


def _version(value: str) -> tuple[int, ...]:
    parts = tuple(int(part) for part in value.split("."))
    return parts + (0,) * (4 - len(parts))


def _deployment_targets(output: str) -> None:
    current = "unknown object"
    deployment = False
    for line in output.splitlines():
        if line.endswith(":"):
            current, deployment = line[:-1], False
            continue
        if command := re.match(r"^\s*cmd (LC_[A-Z0-9_]+)", line):
            deployment = command.group(1) in {"LC_BUILD_VERSION", "LC_VERSION_MIN_IPHONEOS"}
            continue
        version = re.match(r"^\s*(?:minos|version) ([0-9]+(?:\.[0-9]+)*)$", line)
        if deployment and version and _version(version.group(1)) > _version(IOS_DEPLOYMENT_TARGET):
            raise Failure(
                f"{current} targets iOS {version.group(1)}, newer than package minimum "
                f"{IOS_DEPLOYMENT_TARGET}"
            )


def ios(workspace: Workspace, shell: Shell) -> None:
    Artifacts(workspace, shell).ios()


def android(workspace: Workspace, shell: Shell) -> None:
    Artifacts(workspace, shell).android()


def run(workspace: Workspace, shell: Shell, action: str) -> None:
    artifacts = Artifacts(workspace, shell)
    match action:
        case "ios":
            artifacts.ios()
        case "android":
            artifacts.android()
        case "verify":
            artifacts.verify()
        case "verify:ios":
            artifacts.verify_apple()
        case "verify:android":
            artifacts.verify_android()
