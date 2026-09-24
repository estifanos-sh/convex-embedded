import argparse
import json
import os
import platform
import shutil
import sys
import tempfile
import uuid
from pathlib import Path

from tool import mobile, prepare
from tool.commands.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

# Checked in a child: Windows keeps a loaded addon locked for the life of the process.
PROBE = """
const module = require(process.argv[1]);
if (module.bindingContractId?.() !== process.argv[2]) {
  throw new Error(`Native artifact binding contract mismatch after copy: ${process.argv[4]}`);
}
if (module.contractId?.() !== process.argv[3]) {
  throw new Error(`Native artifact wire contract mismatch after copy: ${process.argv[4]}`);
}
"""


def native_target() -> str:
    """The addon directory name, spelled as Node spells `process.platform-process.arch`."""
    arch = {"x86_64": "x64", "amd64": "x64", "aarch64": "arm64"}.get(
        platform.machine().lower(), platform.machine().lower()
    )
    match sys.platform:
        case "darwin":
            return f"darwin-{arch}"
        case "win32":
            return f"win32-{arch}"
        case "linux":
            return f"linux-{arch}-{'gnu' if platform.libc_ver()[0] == 'glibc' else 'musl'}"
        case other:
            return f"{other}-{arch}"


def native(workspace: Workspace, shell: Shell, features: str | None = None) -> Path:
    """The Node addon, built release and copied into `dist/native/<target>`."""
    # Test lanes build with `testkit` for the equivalence harness's hooks; a shipped artifact
    # never does. The contract leaves testkit sources out, so both speak the same binding.
    features = features or workspace.value("CONVEX_EMBEDDED_NATIVE_FEATURES")
    target_dir = workspace.target_dir
    with Budget.open(shell.env).jobserver.acquire(shell, "native build") as built:
        built.run(
            "cargo",
            "build",
            "-p",
            "node",
            "--release",
            "--locked",
            *(["--features", features] if features else []),
            env={"CARGO_TARGET_DIR": str(target_dir)},
        )
    library = {"darwin": "libnode.dylib", "win32": "node.dll"}.get(sys.platform, "libnode.so")
    source = target_dir / "release" / library
    if not source.exists():
        raise Failure(f"native build completed without a release artifact at {source}")
    destination = workspace.package / "dist/native" / native_target() / "convex-embedded.node"
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    probe = (
        Path(tempfile.gettempdir())
        / f"convex-embedded-native-probe-{os.getpid()}-{uuid.uuid4()}.node"
    )
    shutil.copyfile(destination, probe)
    try:
        shell.run(
            "node",
            "-e",
            PROBE,
            probe,
            workspace.contract("src/storage/contract.ts", "CURRENT_STORAGE_BINDING_CONTRACT_ID"),
            workspace.contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID"),
            destination,
        )
    finally:
        probe.unlink(missing_ok=True)
    shell.say(f"Copied native artifact: {destination}")
    return destination


def wasm(workspace: Workspace, shell: Shell, testkit: bool = False) -> Path:
    """The browser WASM artifact; `testkit` adds the counting allocator and is never packed."""
    output = workspace.package / ("dist/wasm-testkit" if testkit else "dist/wasm")
    artifact = output / "index.wasm"
    napi = workspace.bin("napi")
    if shutil.which(napi) is None:
        raise Failure("missing @napi-rs/cli; run `vp install` before building WASM")
    rustc = shell.read("rustup", "which", "rustc").strip()
    with Budget.open(shell.env).jobserver.acquire(shell, "wasm build") as built:
        built.run(
            napi,
            "build",
            "--profile",
            "release-wasm",
            "--target",
            "wasm32-wasip1-threads",
            "--no-js",
            "--manifest-path",
            workspace.root / "crates/node/Cargo.toml",
            "--output-dir",
            output,
            *(["--features", "testkit"] if testkit else []),
            env={
                "CARGO_TARGET_DIR": str(workspace.target_dir),
                "RUSTC": rustc,
                # Rebuilds std size-optimized (collapses ~50 monomorphized sort instantiations);
                # panic_abort must be listed or the build fails with a duplicate lang item.
                "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
                "CARGO_UNSTABLE_BUILD_STD_FEATURES": "optimize_for_size",
            },
        )
    if not artifact.exists():
        raise Failure(f"WASM build did not produce {artifact}")
    wasm_opt = shutil.which(workspace.bin("wasm-opt"))
    if workspace.value("CONVEX_EMBEDDED_SKIP_WASM_OPT") == "1":
        shell.say("Skipping wasm-opt -Oz: CONVEX_EMBEDDED_SKIP_WASM_OPT=1.")
    elif wasm_opt is None:
        raise Failure(
            "missing wasm-opt; run `vp install` to install binaryen, or set "
            "CONVEX_EMBEDDED_SKIP_WASM_OPT=1 for an explicitly unoptimized build"
        )
    else:
        shell.run(
            wasm_opt,
            "-Oz",
            "--strip-debug",
            "--strip-dwarf",
            "--strip-producers",
            "--enable-threads",
            "--enable-bulk-memory",
            "--enable-bulk-memory-opt",
            "--enable-nontrapping-float-to-int",
            artifact,
            "-o",
            artifact,
        )
    (output / "index.debug.wasm").unlink(missing_ok=True)
    (output / "index.d.ts").unlink(missing_ok=True)
    pages = memory_minimum(artifact.read_bytes())
    (output / "memory.json").write_text(
        json.dumps({"initialMemoryPages": pages}, separators=(",", ":")) + "\n"
    )
    shell.say(f"Built WASM artifact: {artifact}")
    return artifact


def memory_minimum(data: bytes) -> int:
    """The minimum page count of the memory a WASM module imports."""
    offset = 8

    def unsigned() -> int:
        nonlocal offset
        value = shift = 0
        while True:
            if offset >= len(data) or shift > 28:
                raise Failure("invalid WASM unsigned LEB")
            byte = data[offset]
            offset += 1
            value |= (byte & 0x7F) << shift
            if byte & 0x80 == 0:
                return value
            shift += 7

    def name() -> None:
        nonlocal offset
        length = unsigned()
        offset += length

    while offset < len(data):
        section = data[offset]
        offset += 1
        end = unsigned() + offset
        if section != 2:
            offset = end
            continue
        for _ in range(unsigned()):
            name()
            name()
            kind = data[offset]
            offset += 1
            if kind == 0:
                unsigned()
            elif kind == 1:
                offset += 1
                flags = unsigned()
                unsigned()
                if flags & 1:
                    unsigned()
            elif kind == 2:
                flags = unsigned()
                minimum = unsigned()
                if flags & 1:
                    unsigned()
                return minimum
            elif kind == 3:
                offset += 2
            else:
                raise Failure("unknown WASM import kind")
        break
    raise Failure("WASM artifact does not import memory")


def package(workspace: Workspace, shell: Shell) -> None:
    """Everything `npm pack` ships: the checked contracts, the TS build, and every artifact."""
    [contract] = Contract.open(workspace, shell)
    contract.check(workspace)
    shell.run(workspace.vp, "pack", cwd=workspace.package)
    wasm(workspace, shell)
    native(workspace, shell)
    mobile.ios(workspace, shell)
    mobile.android(workspace, shell)


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    with Budget.open(shell.env).jobserver.acquire(shell, f"build {args.artifact}") as built:
        _artifact(args, workspace, built)


def _artifact(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    match args.artifact:
        case "native":
            native(workspace, shell, args.features)
        case "wasm":
            wasm(workspace, shell, args.testkit)
        case "mobile":
            target = args.platform
            if target == "eas":
                target = os.environ.get("EAS_BUILD_PLATFORM", "")
                if target not in {"ios", "android"}:
                    raise Failure('EAS_BUILD_PLATFORM must be "android" or "ios" for the EAS hook')
            if args.prepare or args.platform == "eas":
                if target not in {"ios", "android"}:
                    raise Failure("--prepare needs ios, android or eas")
                shell = prepare.Toolchain(workspace, shell, args.dry_run).prepare(target)
                if args.dry_run:
                    print(f"+ uv run tool build mobile {target}")
                    return
            mobile.run(workspace, shell, target)
        case "all":
            package(workspace, shell)


def register(commands: Commands) -> None:
    parser = command(commands, "build", "Build a Rust artifact of the package.", _run)
    parser.add_argument("artifact", choices=["native", "wasm", "mobile", "all"])
    parser.add_argument(
        "platform",
        nargs="?",
        default="verify",
        choices=["ios", "android", "eas", "verify", "verify:ios", "verify:android"],
        help="mobile only: build one platform, or verify the built artifacts (default)",
    )
    parser.add_argument(
        "--features", help="native only: cargo features (default: $CONVEX_EMBEDDED_NATIVE_FEATURES)"
    )
    parser.add_argument(
        "--testkit", action="store_true", help="wasm only: the memory gates' artifact"
    )
    parser.add_argument(
        "--prepare",
        action="store_true",
        help="mobile only: install the pinned rustup, targets, cargo-ndk and NDK first (eas implies it)",
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="mobile --prepare: print, do not run"
    )
