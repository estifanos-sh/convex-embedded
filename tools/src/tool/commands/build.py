from enum import StrEnum
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import sys
from types import MappingProxyType
from typing import Annotated, ClassVar
import uuid

import typer

from tool.contract.contract import Contract
from tool.core.command import Command
from tool.core.error import FailureError, InvalidError, MissingError
from tool.core.flags import Flags
from tool.mobile.artifacts import Artifacts
from tool.mobile.prepare import Toolchain
from tool.wasm import Wasm


class Artifact(StrEnum):
    TS = "ts"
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
    summary = "Build the package's TypeScript, or a Rust artifact of it."
    panel = "Build"
    examples = (
        ("tool build ts", "the package's JavaScript into dist"),
        ("tool build native", "the Node addon into dist/native"),
        ("tool build wasm", "the browser module into dist/wasm"),
        ("tool build wasm --heap", "the browser module counting its heap, for the bench"),
        ("tool build native --heap", "the Node addon counting its heap, for the bench"),
        ("tool build mobile ios --prepare", "the iOS library, toolchain first"),
        ("tool build all", "everything npm pack ships"),
    )

    ARCHES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64"},
    )
    LIBRARIES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {"darwin": "libnode.dylib", "win32": "node.dll"},
    )
    PROBE: ClassVar[Path] = Path(__file__).parents[1] / "node/probe.mts"
    MOBILE: ClassVar[frozenset[str]] = frozenset({Target.IOS, Target.ANDROID})
    # `cargo rustc` builds the library as this one crate type: beside an `rlib`, cargo would drop
    # the profile's LTO.
    LIBRARY: ClassVar[tuple[str, ...]] = ("--lib", "--verbose", "--crate-type")
    # OPFS files the engine's store keeps: its manifest, both logs, a fold's segment, and four
    # segments and merge outputs per level of the store, so the engine's file bound covers a
    # store of ten levels (3^9 folds of 8 MiB) before the pool caps it.
    POOL: ClassVar[int] = 48
    # The browser module's target features. Every engine with OPFS sync access handles runs
    # SIMD (Chrome 91, Firefox 89, Safari 16.4), and LLVM lowers memcpy and memset to v128 loads
    # and stores, which made the module 2% smaller in brotli at no cost in speed.
    WASM_FEATURES: ClassVar[tuple[str, ...]] = ("+simd128",)

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        artifact: Annotated[
            Artifact,
            typer.Argument(
                metavar="ARTIFACT",
                help=(
                    "ts (the package's JavaScript and declarations), native (the Node addon), "
                    "wasm (the browser module), mobile, or all (what npm pack ships)."
                ),
            ),
        ],
        platform: Annotated[
            Target,
            typer.Argument(
                metavar="PLATFORM",
                help=(
                    "mobile: ios, android, eas, or verify the built artifacts (verify:ios, "
                    "verify:android)."
                ),
            ),
        ] = Target.VERIFY,
        *,
        names: Annotated[
            bool,
            typer.Option(
                "--names",
                help="Keep function names for a profiler; never packed.",
                rich_help_panel="wasm",
            ),
        ] = False,
        heap: Annotated[
            bool,
            typer.Option(
                "--heap",
                help="Count every allocation, read by the bench's embedded-heap; never packed.",
                rich_help_panel="wasm and native",
            ),
        ] = False,
        prepare: Annotated[
            bool,
            typer.Option(
                "--prepare",
                help="Install the pinned rustup, targets, cargo-ndk and NDK first; eas implies it.",
                rich_help_panel="mobile",
            ),
        ] = False,
        dry_run: Annotated[
            bool,
            typer.Option(
                "--dry-run",
                help="With --prepare: print, do not run.",
                rich_help_panel="mobile",
            ),
        ] = False,
    ) -> None:
        match artifact:
            case Artifact.TS:
                self.ts()
            case Artifact.NATIVE:
                self.built(self.native(heap=heap))
            case Artifact.WASM:
                if names and heap:
                    raise InvalidError(what="--names with --heap", expected="one of them")
                self.built(self.wasm(names=names, heap=heap))
            case Artifact.MOBILE:
                self.mobile(platform, prepare=prepare, dry_run=dry_run)
            case Artifact.ALL:
                self.package()

    def built(self, artifact: Path) -> None:
        """Say where the artifact landed and how big it is."""
        root = self.workspace.root
        where = artifact.relative_to(root) if artifact.is_relative_to(root) else artifact
        self.output.result(f"{where}  {artifact.stat().st_size / 1_000_000:.1f} MB")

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

    def ts(self) -> None:
        """Build the package's JavaScript and declarations into `dist` (`build:ts`, cached)."""
        self.shell.run(self.workspace.vp, "run", "build:ts", cwd=self.workspace.package)

    def native(self, *, heap: bool = False) -> Path:
        """Build the Node addon and copy it into `dist/native/<target>`.

        `heap` links the counting allocator and exports its readings, for the bench: that addon
        builds under its own profile and target directory, lands outside `dist`, and is never
        packed.
        """
        profile = "release-native-heap" if heap else "release-native"
        target_dir = self.workspace.target_dir / profile if heap else self.workspace.target_dir
        log = self.log(f"native-{profile}" if heap else "native")
        self.shell.logged(log).run(
            "cargo",
            "rustc",
            "-p",
            "node",
            *self.LIBRARY,
            "cdylib",
            "--profile",
            profile,
            *(("--features", "heap") if heap else ()),
            "--locked",
            env={"CARGO_TARGET_DIR": str(target_dir)},
        )
        manifest = self.workspace.root / "Cargo.toml"
        Flags(log, "node", "node").verify(Flags.profile(manifest, profile, self.shell.env))
        source = target_dir / profile / self.LIBRARIES.get(sys.platform, "libnode.so")
        if not source.exists():
            raise FailureError(
                what="native build",
                detail=f"produced no {profile} artifact at {source}",
            )
        destination = (
            self.workspace.scratch / "heap/native" / "convex-embedded.node"
            if heap
            else self.workspace.package / "dist/native" / self.target() / "convex-embedded.node"
        )
        destination.parent.mkdir(parents=True, exist_ok=True)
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

    def wasm(self, *, names: bool = False, heap: bool = False) -> Path:
        """Build the browser WASM artifact.

        `names` keeps the function names a profiler shows, so that artifact is for profiling;
        `heap` links the counting allocator and exports its readings, for the bench. Neither
        lands in `dist`, and neither is ever packed.
        """
        dist = self.workspace.package / "dist/wasm"
        if heap:
            output, profile = self.workspace.scratch / "heap/wasm", "release-wasm-heap"
        elif names:
            output, profile = self.workspace.scratch / "size/wasm", "release-wasm-names"
        else:
            output, profile = dist, "release-wasm"
        artifact = output / "index.wasm"
        rustc = self.shell.read("rustup", "which", "rustc").strip()
        # One target directory and log per profile, so the shipped, names and heap builds run at
        # once.
        target_dir = self.workspace.target_dir / profile
        log = self.log(f"wasm-{profile}")
        self.shell.logged(log).run(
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
            # Joined after `.cargo/config.toml`'s rustflags, and applied to std as build-std
            # rebuilds it.
            "--config",
            "target.wasm32-wasip1-threads.rustflags=["
            + ", ".join(f'"-Ctarget-feature={feature}"' for feature in self.WASM_FEATURES)
            + "]",
            *(("--features", "heap") if heap else ()),
            "--locked",
            env={
                "CARGO_TARGET_DIR": str(target_dir),
                "RUSTC": rustc,
                # Rebuilds std size-optimized (collapses ~50 monomorphized sort instantiations);
                # panic_abort must be listed or the build fails with a duplicate lang item.
                "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
                "CARGO_UNSTABLE_BUILD_STD_FEATURES": "optimize_for_size",
            },
        )
        manifest = self.workspace.root / "Cargo.toml"
        Flags(log, "node", "node").verify(
            Flags.profile(manifest, profile, self.shell.env),
            std="optimize_for_size",
            features=self.WASM_FEATURES,
        )
        built_module = target_dir / f"wasm32-wasip1-threads/{profile}/node.wasm"
        if not built_module.exists():
            raise FailureError(what="WASM build", detail=f"produced no {built_module}")
        output.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(built_module, artifact)
        self.optimize(artifact, names=names)
        pages = Wasm(artifact.read_bytes()).memory()
        # The files the store keeps beside its storage path, which the worker opens before it
        # instantiates the module: the engine's pool of manifest, logs and segments.
        files = ["", *(f"-{at}" for at in range(1, self.POOL))]
        (output / "memory.json").write_text(
            json.dumps({"initialMemoryPages": pages, "files": files}, separators=(",", ":")) + "\n",
        )
        self.shell.say(f"Built WASM artifact: {artifact}")
        return artifact

    def lsm(self) -> Path:
        """Build the log-structured engine's WASM module the browser bench loads.

        It goes through the shipped browser module's pipeline (`release-wasm` as one cdylib,
        size-optimized std, `wasm-opt -Oz`), so the bench compares the engine as the store ships it.
        """
        profile = "release-wasm"
        target_dir = self.workspace.target_dir / profile
        log = self.log("wasm-lsm")
        self.shell.logged(log).run(
            "cargo",
            "rustc",
            "-p",
            "lsm",
            *self.LIBRARY,
            "cdylib",
            "--profile",
            profile,
            "--target",
            "wasm32-unknown-unknown",
            "--locked",
            # The engine's own opt-level override leaves its root unit with cargo's default
            # strip, so the profile's is passed to the root rustc again.
            "--",
            "-C",
            "strip=symbols",
            env={
                "CARGO_TARGET_DIR": str(target_dir),
                "RUSTC": self.shell.read("rustup", "which", "rustc").strip(),
                "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
                "CARGO_UNSTABLE_BUILD_STD_FEATURES": "optimize_for_size",
            },
        )
        settings = Flags.profile(self.workspace.root / "Cargo.toml", profile, self.shell.env)
        overrides = settings.pop("package", {})
        # The root is one of the profile's overridden packages, which cargo builds by its override
        # and strips of debuginfo alone, as it does every overridden package; no other one is in
        # its graph.
        own = overrides.get("lsm", {}) if isinstance(overrides, dict) else {}
        settings = {key: value for key, value in settings.items() if key != "strip"} | own
        Flags(log, "lsm", "lsm").verify(settings, std="optimize_for_size")
        output = self.workspace.package / "dist/lsm"
        output.mkdir(parents=True, exist_ok=True)
        artifact = output / "lsm.wasm"
        shutil.copyfile(target_dir / f"wasm32-unknown-unknown/{profile}/lsm.wasm", artifact)
        self.optimize(artifact)
        self.shell.say(f"Built engine WASM module: {artifact}")
        return artifact

    def race(self) -> Path:
        """Build the merge trace race's WASM module the browser race loads.

        It builds under the shipped browser module's profile (`release-wasm`), so the engine runs
        as the store's module runs it.
        """
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "race",
            "--profile",
            "release-wasm",
            "--target",
            "wasm32-unknown-unknown",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        output = self.workspace.package / "dist/race"
        output.mkdir(parents=True, exist_ok=True)
        artifact = output / "race.wasm"
        shutil.copyfile(
            self.workspace.target_dir / "wasm32-unknown-unknown/release-wasm/race.wasm",
            artifact,
        )
        self.shell.say(f"Built merge race WASM module: {artifact}")
        return artifact

    def race_native(self) -> Path:
        """Build the native merge trace race, which links the engines it races ours beside."""
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "race",
            "--release",
            "--example",
            "race",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        return self.workspace.target_dir / "release/examples/race"

    def walker(self) -> Path:
        """Build the walker's Rust parity harness (`crates/sequence/examples/parity.rs`)."""
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "sequence",
            "--release",
            "--example",
            "parity",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        return self.workspace.target_dir / "release/examples/parity"

    def kinds(self) -> Path:
        """Build model A's kinds harness (`crates/sequence/examples/kinds.rs`)."""
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "sequence",
            "--release",
            "--example",
            "kinds",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        return self.workspace.target_dir / "release/examples/kinds"

    def proto_device(self) -> Path:
        """Build protocol v19's prototype device (`crates/proto/examples/device.rs`)."""
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "proto",
            "--release",
            "--example",
            "device",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        return self.workspace.target_dir / "release/examples/device"

    def walker_wasm(self) -> Path:
        """Build the walker's Rust parity harness for `wasm32-wasip1`, run under Node's WASI."""
        self.shell.run(
            "cargo",
            "build",
            "-p",
            "sequence",
            "--release",
            "--example",
            "parity",
            "--target",
            "wasm32-wasip1",
            env={"CARGO_TARGET_DIR": str(self.workspace.target_dir)},
        )
        return self.workspace.target_dir / "wasm32-wasip1/release/examples/parity.wasm"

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
            "--enable-simd",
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
        contract.check(self.workspace, self.shell)
        self.shell.run(self.workspace.vp, "pack", cwd=self.workspace.package)
        self.wasm()
        self.native()
        artifacts = Artifacts(self.workspace, self.shell)
        artifacts.ios()
        artifacts.android()
