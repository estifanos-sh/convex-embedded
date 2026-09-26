from contextlib import nullcontext
from enum import StrEnum
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import sys
from types import MappingProxyType
from typing import TYPE_CHECKING, ClassVar, override
import uuid

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import FailureError, InvalidError, MissingError
from tool.core.flags import Flags
from tool.mobile.artifacts import Artifacts
from tool.mobile.prepare import Toolchain
from tool.wasm import Wasm

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Artifact(StrEnum):
    NATIVE = "native"
    WASM = "wasm"
    MOBILE = "mobile"
    ALL = "all"


class Target(StrEnum):
    IOS = "ios"
    ANDROID = "android"
    EAS = "eas"
    VERIFY = "verify"
    VERIFY_IOS = "verify:ios"
    VERIFY_ANDROID = "verify:android"


class Build(Command):
    name = "build"
    summary = "Build a Rust artifact of the package."

    ARCHES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64"},
    )
    LIBRARIES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {"darwin": "libnode.dylib", "win32": "node.dll"},
    )
    PROBE: ClassVar[Path] = Path(__file__).parents[1] / "node/probe.mts"
    MOBILE: ClassVar[frozenset[str]] = frozenset({Target.IOS, Target.ANDROID})
    # `cargo rustc` builds the library as this one crate type: beside the `rlib` the crates' own
    # tests link, cargo would drop the profile's LTO.
    LIBRARY: ClassVar[tuple[str, ...]] = ("--lib", "--verbose", "--crate-type")
    EMNAPI: ClassVar[str] = (
        "require('path').join(require.resolve('emnapi/package.json', "
        "{ paths: [require.resolve('@napi-rs/cli/package.json')] }), '..', 'lib', "
        "'wasm32-wasip1-threads')"
    )
    # OPFS files the engine's store keeps: its manifest, logs and about log2(bytes) segments.
    POOL: ClassVar[int] = 16

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("artifact", choices=list(Artifact))
        parser.add_argument(
            "platform",
            nargs="?",
            default=Target.VERIFY,
            choices=list(Target),
            help="mobile only: build one platform, or verify the built artifacts (default)",
        )
        parser.add_argument(
            "--features",
            help="native only: cargo features (default: $CONVEX_EMBEDDED_NATIVE_FEATURES)",
        )
        parser.add_argument(
            "--testkit",
            action="store_true",
            help="wasm only: the memory gates' artifact",
        )
        parser.add_argument(
            "--names",
            action="store_true",
            help="wasm only: keep function names for a profiler (never packed)",
        )
        parser.add_argument(
            "--prepare",
            action="store_true",
            help=(
                "mobile only: install the pinned rustup, targets, cargo-ndk and NDK first "
                "(eas implies it)"
            ),
        )
        parser.add_argument(
            "--dry-run",
            action="store_true",
            help="mobile --prepare: print, do not run",
        )

    @override
    def run(self, args: Namespace) -> None:
        with Budget.open(self.shell.env).jobserver.acquire(
            self.shell,
            f"build {args.artifact}",
        ) as built:
            build = Build(self.workspace, built, self.output)
            match args.artifact:
                case Artifact.NATIVE:
                    build.native(args.features)
                case Artifact.WASM:
                    build.wasm(testkit=args.testkit, names=args.names)
                case Artifact.MOBILE:
                    build.mobile(args.platform, prepare=args.prepare, dry_run=args.dry_run)
                case Artifact.ALL:
                    build.package()

    @classmethod
    def target(cls) -> str:
        """Return the addon directory name, as Node spells `process.platform-process.arch`."""
        machine = platform.machine().lower()
        arch = cls.ARCHES.get(machine, machine)
        match sys.platform:
            case "darwin":
                return f"darwin-{arch}"
            case "win32":
                return f"win32-{arch}"
            case "linux":
                return f"linux-{arch}-{'gnu' if platform.libc_ver()[0] == 'glibc' else 'musl'}"
            case other:
                return f"{other}-{arch}"

    def native(self, features: str | None = None) -> Path:
        """Build the Node addon and copy it into `dist/native/<target>`."""
        # Test lanes build with `testkit` for the equivalence harness's hooks; a shipped artifact
        # never does. The contract leaves testkit sources out, so both speak the same binding.
        features = features or self.workspace.value("CONVEX_EMBEDDED_NATIVE_FEATURES")
        # A testkit addon only runs tests, so it takes the test profile: its dependencies are the
        # ones nextest already built, where the shipped profile's single codegen unit rebuilds
        # turso and convex from scratch for minutes.
        profile = "dev" if features and "testkit" in features.split(",") else "release-native"
        target_dir = self.workspace.target_dir
        log = self.log("native")
        with Budget.open(self.shell.env).jobserver.acquire(self.shell, "native build") as built:
            built.logged(log).run(
                "cargo",
                "rustc",
                "-p",
                "node",
                *self.LIBRARY,
                "cdylib",
                "--profile",
                profile,
                "--locked",
                *(["--features", features] if features else []),
                env={"CARGO_TARGET_DIR": str(target_dir)},
            )
        if profile != "dev":
            manifest = self.workspace.root / "Cargo.toml"
            Flags(log, "node", "node").verify(Flags.profile(manifest, profile, self.shell.env))
        output = "debug" if profile == "dev" else profile
        source = target_dir / output / self.LIBRARIES.get(sys.platform, "libnode.so")
        if not source.exists():
            raise FailureError(
                what="native build",
                detail=f"produced no {profile} artifact at {source}",
            )
        destination = (
            self.workspace.package / "dist/native" / self.target() / "convex-embedded.node"
        )
        destination.parent.mkdir(parents=True, exist_ok=True)
        with Dist.open(self.workspace).write(self.shell, "native build"):
            # macOS caches a code signature per file, so an addon rewritten in place is killed
            # (SIGKILL) when it loads; the new build goes to a fresh inode.
            destination.unlink(missing_ok=True)
            shutil.copyfile(source, destination)
        probe = (
            self.workspace.scratch
            / f"convex-embedded-native-probe-{os.getpid()}-{uuid.uuid4()}.node"
        )
        shutil.copyfile(destination, probe)
        try:
            self.shell.run(
                "node",
                self.PROBE,
                probe,
                self.workspace.contract(
                    "src/storage/contract.ts",
                    "CURRENT_STORAGE_BINDING_CONTRACT_ID",
                ),
                self.workspace.contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID"),
                destination,
            )
        finally:
            probe.unlink(missing_ok=True)
        self.shell.say(f"Copied native artifact: {destination}")
        return destination

    def wasm(self, *, testkit: bool = False, names: bool = False) -> Path:
        """Build the browser WASM artifact.

        `testkit` adds the counting allocator, and its artifact is never packed. `names` keeps the
        function names a profiler shows, so that artifact is for profiling and is never packed.
        """
        dist = self.workspace.package / ("dist/wasm-testkit" if testkit else "dist/wasm")
        output = self.workspace.scratch / "size/wasm" if names else dist
        profile = (
            "release-wasm-names" if names else "release-wasm-testkit" if testkit else "release-wasm"
        )
        artifact = output / "index.wasm"
        emnapi = self.shell.read("node", "-p", self.EMNAPI, cwd=self.workspace.package).strip()
        rustc = self.shell.read("rustup", "which", "rustc").strip()
        # One target directory and log per profile, so the shipped, testkit and names builds run at
        # once.
        target_dir = self.workspace.target_dir / profile
        log = self.log(f"wasm-{profile}")
        # The names build writes outside `dist`, so it takes no lock the test lanes wait on.
        with (
            (
                nullcontext(self.shell)
                if names
                else Dist.open(self.workspace).write(self.shell, "wasm build")
            ) as writing,
            Budget.open(writing.env).jobserver.acquire(writing, "wasm build") as built,
        ):
            built.logged(log).run(
                "cargo",
                "rustc",
                "-p",
                "node",
                *self.LIBRARY,
                "cdylib",
                "--profile",
                profile,
                "--target",
                "wasm32-wasip1-threads",
                "--locked",
                *(["--features", "testkit"] if testkit else []),
                env={
                    "CARGO_TARGET_DIR": str(target_dir),
                    # The emnapi archive napi-build links; napi's own CLI resolved it the same way.
                    "EMNAPI_LINK_DIR": emnapi,
                    "RUSTC": rustc,
                    # Rebuilds std size-optimized (collapses ~50 monomorphized sort instantiations);
                    # panic_abort must be listed or the build fails with a duplicate lang item.
                    "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
                    "CARGO_UNSTABLE_BUILD_STD_FEATURES": "optimize_for_size",
                },
            )
            manifest = self.workspace.root / "Cargo.toml"
            Flags(log, "node", "node").verify(
                Flags.profile(manifest, profile, built.env),
                std="optimize_for_size",
            )
            built_module = target_dir / f"wasm32-wasip1-threads/{profile}/node.wasm"
            if not built_module.exists():
                raise FailureError(what="WASM build", detail=f"produced no {built_module}")
            output.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(built_module, artifact)
            # Still under the `dist` lock: wasm-opt rewrites the module in place.
            self.optimize(artifact, names=names)
            pages = Wasm(artifact.read_bytes()).memory()
            # The files the store keeps beside its storage path, which the worker opens before it
            # instantiates the module: the engine's pool of manifest, logs and segments.
            files = ["", *(f"-{at}" for at in range(1, self.POOL))]
            (output / "memory.json").write_text(
                json.dumps({"initialMemoryPages": pages, "files": files}, separators=(",", ":"))
                + "\n",
            )
        self.shell.say(f"Built WASM artifact: {artifact}")
        return artifact

    def lsm(self) -> Path:
        """Build the log-structured engine's WASM module the browser bench loads."""
        with Budget.open(self.shell.env).jobserver.acquire(self.shell, "lsm build") as built:
            built.run(
                "cargo",
                "build",
                "-p",
                "lsm",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
            )
        output = self.workspace.package / "dist/lsm"
        output.mkdir(parents=True, exist_ok=True)
        artifact = output / "lsm.wasm"
        shutil.copyfile(
            self.workspace.target_dir / "wasm32-unknown-unknown/release/lsm.wasm",
            artifact,
        )
        self.shell.say(f"Built engine WASM module: {artifact}")
        return artifact

    def optimize(self, artifact: Path, *, names: bool = False) -> None:
        wasm_opt = shutil.which(self.workspace.bin("wasm-opt"))
        if self.workspace.value("CONVEX_EMBEDDED_SKIP_WASM_OPT") == "1":
            self.shell.say("Skipping wasm-opt -Oz: CONVEX_EMBEDDED_SKIP_WASM_OPT=1.")
            return
        if wasm_opt is None:
            raise MissingError(
                what="wasm-opt",
                fix=(
                    "run `vp install` to install binaryen, or set "
                    "CONVEX_EMBEDDED_SKIP_WASM_OPT=1 for an explicitly unoptimized build"
                ),
            )
        linked = hashlib.sha256(artifact.read_bytes()).digest()
        self.shell.run(
            wasm_opt,
            "-Oz",
            # LLVM has already inlined; binaryen inlining each one-caller function again unrolls
            # distinct call sites into bodies brotli cannot share (-7% brotli, +3% raw).
            "--one-caller-inline-max-function-size",
            "0",
            *(("-g", "--strip-dwarf") if names else ("--strip-debug", "--strip-dwarf")),
            "--strip-producers",
            "--enable-threads",
            "--enable-bulk-memory",
            "--enable-bulk-memory-opt",
            "--enable-nontrapping-float-to-int",
            artifact,
            "-o",
            artifact,
        )
        if hashlib.sha256(artifact.read_bytes()).digest() == linked:
            raise FailureError(what="wasm-opt", detail=f"left {artifact} byte-identical")

    def log(self, artifact: str) -> Path:
        """Return a fresh log for an artifact's cargo output, which `Flags` reads settings from."""
        log = self.workspace.scratch / f"build/{artifact}.log"
        log.parent.mkdir(parents=True, exist_ok=True)
        log.unlink(missing_ok=True)
        self.shell.say(f"cargo output: {log}")
        return log

    def mobile(self, target: str, *, prepare: bool, dry_run: bool) -> None:
        shell = self.shell
        if target == Target.EAS:
            target = os.environ.get("EAS_BUILD_PLATFORM", "")
            if target not in self.MOBILE:
                raise InvalidError(what="EAS_BUILD_PLATFORM", expected='"android" or "ios"')
            prepare = True
        if prepare:
            if target not in self.MOBILE:
                raise InvalidError(
                    what="--prepare",
                    expected="ios, android or eas",
                    received=target,
                )
            shell = Toolchain(self.workspace, shell, dry_run=dry_run).prepare(target)
            if dry_run:
                self.output.result(f"+ uv run tool build mobile {target}")
                return
        Artifacts(self.workspace, shell).run(target)

    def package(self) -> None:
        """Build everything `npm pack` ships: checked contracts, the TS build, every artifact."""
        [contract] = Contract.open(self.workspace, self.shell)
        contract.check(self.workspace)
        with Dist.open(self.workspace).write(self.shell, "vp pack") as writing:
            writing.run(self.workspace.vp, "pack", cwd=self.workspace.package)
        self.wasm()
        self.native()
        artifacts = Artifacts(self.workspace, self.shell)
        artifacts.ios()
        artifacts.android()
