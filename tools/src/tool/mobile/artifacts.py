import json
from pathlib import Path
import re
import shutil
import sys
from types import MappingProxyType
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import InvalidError, MismatchError, MissingError, RefusalError, ToolError
from tool.core.flags import Flags
from tool.mobile.apple import AppleSlice
from tool.mobile.deployment import Deployment
from tool.mobile.sdk import Sdk

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Artifacts:
    """Builds and verifies the mobile libraries under `packages/embedded/native`."""

    LIBRARY: ClassVar[str] = "libconvex_embedded_mobile"
    PROFILE: ClassVar[str] = "release-native"
    # `cargo rustc` builds the library as the one crate type a platform links: beside the `rlib`
    # the crate's own tests link, cargo would drop the profile's LTO.
    CRATE: ClassVar[tuple[str, ...]] = (
        "--package",
        "mobile",
        "--lib",
        "--profile",
        PROFILE,
        "--locked",
        "--verbose",
        "--crate-type",
    )
    ANDROID_API: ClassVar[str] = "24"
    ANDROID_MACHINES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {
            "arm64-v8a": "AArch64",
            "armeabi-v7a": "ARM",
            "x86": "Intel 80386",
            "x86_64": "Advanced Micro Devices X86-64",
        },
    )
    # Android 15 devices use 16 KiB pages; every LOAD segment must be aligned to them.
    PAGE_ALIGNMENT: ClassVar[int] = 0x4000
    # `otool -l` takes the objects in batches, so a large archive never overruns ARG_MAX.
    OTOOL_BATCH: ClassVar[int] = 64
    C_SYMBOLS: ClassVar[tuple[str, ...]] = (
        "cem_bridge_contract_id",
        "cem_storage_binding_contract_id",
        "cem_wire_contract_id",
        "cem_open_path",
        "cem_delete_path",
        "cem_request",
        "cem_frame",
        "cem_clock_read_value",
        "cem_export_file",
        "cem_file_chunk",
        "cem_file_append",
        "cem_close",
        "cem_rows_walk",
        "cem_buffer_free",
    )
    JNI_SYMBOLS: ClassVar[tuple[str, ...]] = tuple(
        f"Java_dev_convex_embedded_mobile_Native_{name}"
        for name in (
            "bridgeContractId",
            "storageBindingContractId",
            "wireContractId",
            "open",
            "delete",
            "call",
            "frame",
            "clockRead",
            "exportFile",
            "fileChunk",
            "fileAppend",
            "close",
        )
    )
    # The C the Android module's row builder (`android/CMakeLists.txt`) links against.
    ROW_SYMBOLS: ClassVar[tuple[str, ...]] = ("cem_rows_walk", "cem_buffer_free")
    CONTRACTS: ClassVar[tuple[tuple[str, str, str], ...]] = (
        ("mobile bridge", "src/expo/contract.ts", "CURRENT_MOBILE_BRIDGE_CONTRACT_ID"),
        ("storage binding", "src/storage/contract.ts", "CURRENT_STORAGE_BINDING_CONTRACT_ID"),
        ("wire", "src/expo/contract.ts", "CURRENT_WIRE_CONTRACT_ID"),
    )

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.sdk = Sdk(workspace)
        self.target_dir = workspace.target_dir
        self.shell = shell.with_env({"CARGO_TARGET_DIR": str(self.target_dir)})
        self.native = workspace.package / "native"
        self.header = workspace.root / "crates/mobile/include/convex_embedded_mobile.h"

    def run(self, action: str) -> None:
        match action:
            case "ios":
                self.ios()
            case "android":
                self.android()
            case "verify":
                self.verify()
            case "verify:ios":
                self.verify_apple()
            case "verify:android":
                self.verify_android()

    def apple_slices(self) -> list[AppleSlice]:
        return [AppleSlice(triple) for triple in self.sdk.slices(Sdk.IOS_TRIPLES)]

    def ios(self) -> None:
        if sys.platform != "darwin":
            raise RefusalError(action="build iOS XCFrameworks", reason="they need Xcode on macOS")
        chosen = self.apple_slices()
        for entry in chosen:
            log = self.log(entry.triple)
            self.shell.logged(log).run(
                "cargo",
                "rustc",
                *self.CRATE,
                "staticlib",
                "--target",
                entry.triple,
                env={"IPHONEOS_DEPLOYMENT_TARGET": Sdk.IOS_DEPLOYMENT_TARGET},
            )
            self.flags(log)
        work = self.target_dir / "mobile-xcframework"
        headers = work / "headers"
        destination = self.native / "apple/ConvexEmbedded.xcframework"
        shutil.rmtree(work, ignore_errors=True)
        shutil.rmtree(destination, ignore_errors=True)
        headers.mkdir(parents=True)
        shutil.copyfile(self.header, headers / "convex_embedded_mobile.h")
        (headers / "module.modulemap").write_text(
            'module ConvexEmbeddedMobile { header "convex_embedded_mobile.h" export * }\n',
        )
        libraries: list[str] = []
        for entry in chosen:
            library = self.target_dir / entry.triple / self.PROFILE / f"{self.LIBRARY}.a"
            self.require(library)
            libraries += ["-library", str(library), "-headers", str(headers)]
        destination.parent.mkdir(parents=True, exist_ok=True)
        self.shell.run("xcodebuild", "-create-xcframework", *libraries, "-output", destination)
        self.verify_apple()

    def android(self) -> None:
        ndk = self.sdk.android_ndk()
        self.sdk.verify_cargo_ndk(self.shell)
        self.sdk.verify_ndk(ndk)
        abis = self.sdk.slices(Sdk.ANDROID_ABIS)
        output = self.target_dir / "mobile-android"
        shutil.rmtree(output, ignore_errors=True)
        for abi in abis:
            log = self.log(abi)
            self.shell.logged(log).run(
                "cargo",
                "ndk",
                "--platform",
                self.ANDROID_API,
                "--target",
                abi,
                "--output-dir",
                output,
                "rustc",
                *self.CRATE,
                "cdylib",
                env={"ANDROID_NDK_HOME": str(ndk), "ANDROID_NDK_ROOT": str(ndk)},
            )
            self.flags(log)
        for abi in abis:
            source = output / abi / f"{self.LIBRARY}.so"
            self.require(source)
            destination = self.native / "android" / abi / f"{self.LIBRARY}.so"
            destination.parent.mkdir(parents=True, exist_ok=True)
            source.replace(destination)
        # The module's row builder (`android/CMakeLists.txt`) compiles against the library's header.
        include = self.native / "android/include"
        include.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(self.header, include / "convex_embedded_mobile.h")
        self.verify_android()

    def log(self, slice_: str) -> Path:
        """Return a fresh log for one slice's cargo output, which `Flags` reads settings from."""
        log = self.workspace.scratch / f"build/mobile-{slice_}.log"
        log.parent.mkdir(parents=True, exist_ok=True)
        log.unlink(missing_ok=True)
        self.shell.say(f"cargo output: {log}")
        return log

    def flags(self, log: Path) -> None:
        settings = Flags.profile(self.workspace.root / "Cargo.toml", self.PROFILE, self.shell.env)
        Flags(log, "mobile", self.LIBRARY.removeprefix("lib")).verify(settings)

    def verify(self) -> None:
        self.verify_apple()
        self.verify_android()

    def verify_header(self) -> None:
        text = self.header.read_text()
        for symbol in self.C_SYMBOLS:
            if symbol not in text:
                raise MissingError(what=f"{symbol} in the mobile C header")

    def verify_apple(self) -> None:
        self.verify_header()
        framework = self.native / "apple/ConvexEmbedded.xcframework"
        if not framework.exists():
            raise MissingError(what=f"mobile Apple artifact {framework}")
        info = framework / "Info.plist"
        self.require(info)
        expected = self.apple_slices()
        if sys.platform != "darwin":
            plist_text = info.read_text()
            for entry in expected:
                if entry.identifier not in plist_text:
                    raise MissingError(what=f"{entry.identifier} in the Apple XCFramework")
                self.apple_files(framework, entry.identifier, f"{self.LIBRARY}.a", "Headers")
            return
        plist = json.loads(self.shell.read("plutil", "-convert", "json", "-o", "-", info))
        libraries = plist.get("AvailableLibraries") or []
        if len(libraries) != len(expected):
            names = ", ".join(entry.identifier for entry in expected)
            raise InvalidError(what="the Apple XCFramework's slices", expected=f"exactly {names}")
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
                or entry.get("BinaryPath") != f"{self.LIBRARY}.a"
            ):
                what = f"the Apple XCFramework's {wanted.identifier} declaration"
                raise InvalidError(what=what, expected=f"an ios arm64 {self.LIBRARY}.a slice")
            library = self.apple_files(
                framework,
                wanted.identifier,
                entry["LibraryPath"],
                entry["HeadersPath"],
            )
            self.apple_symbols(library)

    def apple_files(
        self,
        root: Path,
        identifier: str,
        library_path: str,
        headers_path: str,
    ) -> Path:
        library = root / identifier / library_path
        headers = root / identifier / headers_path
        self.require(library)
        self.contract_ids(library, identifier)
        header = headers / "convex_embedded_mobile.h"
        module_map = headers / "module.modulemap"
        self.require(header)
        self.require(module_map)
        if 'header "convex_embedded_mobile.h"' not in module_map.read_text():
            raise InvalidError(
                what=f"the {identifier} module map",
                expected="one naming its header",
            )
        text = header.read_text()
        for symbol in self.C_SYMBOLS:
            if symbol not in text:
                raise MissingError(what=f"{symbol} in the {identifier} packaged header")
        return library

    def apple_symbols(self, library: Path) -> None:
        architecture = self.shell.read("xcrun", "lipo", "-archs", library).strip()
        if architecture != "arm64":
            raise MismatchError(
                what=f"{library}'s architecture",
                expected="arm64",
                found=architecture,
            )
        with self.workspace.temporary("convex-embedded-mobile-") as scratch:
            work = Path(scratch)
            members = [
                member
                for member in self.shell.read("xcrun", "ar", "-t", library).splitlines()
                if member.startswith("convex_embedded_mobile") and member.endswith(".o")
            ]
            if not members:
                raise MissingError(what=f"{architecture} object files in {library}")
            symbols = ""
            for member in members:
                self.shell.read("xcrun", "ar", "-x", library, member, cwd=work)
                symbols += self.shell.read("xcrun", "nm", "-gUj", work / member, cwd=work)
            self.require_symbols(symbols, self.C_SYMBOLS, f"{library} ({architecture})")
        deployment = Deployment(Sdk.IOS_DEPLOYMENT_TARGET)
        with self.workspace.temporary("convex-embedded-deployment-") as scratch:
            work = Path(scratch)
            self.shell.read("xcrun", "ar", "-x", library, cwd=work)
            objects = sorted(work.glob("*.o"))
            if not objects:
                raise MissingError(what=f"object files in {library}")
            for start in range(0, len(objects), self.OTOOL_BATCH):
                batch = objects[start : start + self.OTOOL_BATCH]
                deployment.check(self.shell.read("xcrun", "otool", "-l", *batch))

    def verify_android(self) -> None:
        self.verify_header()
        self.require(self.native / "android/include/convex_embedded_mobile.h")
        readelf, nm = self.android_tool("llvm-readelf"), self.android_tool("llvm-nm")
        for abi in self.sdk.slices(Sdk.ANDROID_ABIS):
            library = self.native / "android" / abi / f"{self.LIBRARY}.so"
            self.require(library)
            self.contract_ids(library, abi)
            if self.ANDROID_MACHINES[abi] not in self.shell.read(readelf, "-hW", library):
                raise InvalidError(what=f"the {abi} Android artifact", expected="built for its ABI")
            alignments = [
                int(line.split()[-1], 16)
                for line in self.shell.read(readelf, "-lW", library).splitlines()
                if re.match(r"^\s*LOAD\s", line)
            ]
            if not alignments or any(alignment < self.PAGE_ALIGNMENT for alignment in alignments):
                raise InvalidError(
                    what=f"the {abi} Android artifact",
                    expected="16 KiB page aligned",
                )
            symbols = self.shell.read(nm, "-D", "--defined-only", "--just-symbol-name", library)
            self.require_symbols(symbols, self.JNI_SYMBOLS, abi)
            self.require_symbols(symbols, self.ROW_SYMBOLS, abi)

    def android_tool(self, name: str) -> str:
        try:
            ndk = self.sdk.android_ndk()
        except ToolError:
            return "readelf" if name == "llvm-readelf" else "nm"
        prebuilt = ndk / "toolchains/llvm/prebuilt"
        hosts = [entry for entry in prebuilt.iterdir() if not entry.name.startswith(".")]
        if len(hosts) != 1:
            raise MissingError(what=f"one {name} under {prebuilt}", fix=f"found {len(hosts)} hosts")
        tool = hosts[0] / "bin" / name
        self.require(tool)
        return str(tool)

    def contract_ids(self, path: Path, name: str) -> None:
        data = path.read_bytes()
        for label, source, constant in self.CONTRACTS:
            value = self.workspace.contract(source, constant)
            if value.encode() not in data:
                raise MissingError(what=f"the current {label} contract ID {value} in {name}")

    @staticmethod
    def require(path: Path) -> None:
        if not path.exists() or path.stat().st_size == 0:
            raise MissingError(what=f"or empty mobile artifact {path}")

    @staticmethod
    def require_symbols(output: str, symbols: tuple[str, ...], name: str) -> None:
        exported = {line.strip().removeprefix("_") for line in output.splitlines() if line.strip()}
        for symbol in symbols:
            if symbol not in exported:
                raise MissingError(what=f"native symbol {symbol} in {name}")
