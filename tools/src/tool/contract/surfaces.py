from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re
from types import MappingProxyType
from typing import TYPE_CHECKING, ClassVar, Self

from tool.contract.rustdoc import Rustdoc

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

type Crate = tuple[str, bool, frozenset[str] | None]


@dataclass(frozen=True, slots=True)
class Surfaces:
    """The compilers' view of every boundary.

    That is rustdoc JSON for its crates, the declarations tsc emits, comments removed, that each
    TypeScript side's roots export or name transitively, the bytes the store's record codecs write
    for its samples, which its layout identity digests, and the digest of the frames the merge
    encoder writes for its fixed histories. A byte-format change made alike in both engines keeps
    every signature and still breaks older deployed peers, so the encoder's output is digested into
    the wire identity.
    """

    # The merge crate's wire and frame vocabulary: what a device encodes and a deployment decodes.
    MERGE_WIRE: ClassVar[frozenset[str]] = frozenset(
        {
            "protocol",
            "bytes",
            "token",
            "checkpoint",
            "encode_group",
            "AuthoredOperation",
            "EncodeError",
            "GroupHeader",
            "Prelude",
            "Update",
            "witness",
            "canonical_bytes",
            "decode_group",
            "decode_group_id",
            "WireError",
            "Refusal",
            "ContainerId",
            "ElementId",
            "GroupId",
            "NodeId",
            "OperationId",
            "PositionId",
            "ScalarId",
        },
    )
    # The remote crate's request and answer shapes, and the bounds it enforces on them.
    REMOTE_WIRE: ClassVar[frozenset[str]] = frozenset({"push", "pull", "page", "upload"})
    # The crates whose API is each boundary; whether private items count (the mobile crate is the
    # bridge itself, so its private model types and handlers cross it); and, for a crate only part
    # of whose API crosses, the root items that do.
    CRATES: ClassVar[Mapping[str, tuple[Crate, ...]]] = MappingProxyType(
        {
            # The device's serde shapes of the push, pull, page and upload requests and answers.
            "wire": (("merge", False, MERGE_WIRE), ("remote", False, REMOTE_WIRE)),
            "storage": (
                ("binding", False, None),
                ("node", False, None),
                ("storage", False, None),
                ("value", False, None),
            ),
            "mobile": (("mobile", True, None),),
            "browser": (),
        },
    )
    DECLARATIONS: ClassVar[Mapping[str, tuple[str, ...]]] = MappingProxyType(
        {
            "wire": ("src/merge/frame.ts", "src/merge/wire.ts"),
            "storage": (
                "src/storage/call.ts",
                "src/storage/native.ts",
                "src/browser/store.ts",
                "src/storage/artifact.ts",
            ),
            "mobile": ("src/expo/runtime.ts", "src/expo/store.ts"),
            "browser": (
                "src/browser/coordinator/protocol.ts",
                "src/browser/protocol.ts",
                "src/browser/identity.ts",
            ),
        },
    )
    # Prunes tsc's output to the declarations a side's roots export and those name, transitively:
    # tsc emits every module the roots import, bodies' imports too, which no peer sees.
    REACH: ClassVar[Path] = Path(__file__).parents[1] / "node/reach.mts"
    # This command's own outputs; a surface that read them would derive an identity from itself.
    GENERATED: ClassVar[re.Pattern[str]] = re.compile(
        r"(^|/)(_generated/|contract/generated\.d\.ts$|contract\.d\.ts$)",
    )
    # One stored record of each kind and branch, written by the store's own codecs.
    RECORDS = ("run", "-q", "--locked", "-p", "storage", "--example", "records")
    # One or more groups of every operation, container, value and witness form, as the device
    # authors them.
    FRAMES = ("run", "-q", "--locked", "-p", "merge", "--example", "frames")
    # Dependencies are capped; the workspace's own crates build warning-free or the contract fails.
    RUSTDOC = (
        "-Z",
        "unstable-options",
        "--output-format",
        "json",
        "--cap-lints",
        "allow",
        "-D",
        "warnings",
    )
    TSC = (
        "--ignoreConfig",
        "--declaration",
        "--emitDeclarationOnly",
        "--removeComments",
        "--noCheck",
        "--skipLibCheck",
        "--target",
        "esnext",
        "--module",
        "preserve",
        "--moduleResolution",
        "bundler",
        "--allowImportingTsExtensions",
        "--resolveJsonModule",
        "--types",
        "node",
        "--lib",
        "es2024,esnext.disposable",
    )

    rust: dict[str, object]
    typescript: dict[str, dict[str, str]]
    records: str
    frames: str

    @classmethod
    def open(cls, workspace: Workspace, shell: Shell) -> Self:
        # Its own target directory, so rustdoc never waits on cargo's lock behind a test build.
        shell = shell.with_env({"CARGO_TARGET_DIR": str(workspace.target_dir / "contract")})
        records = shell.read("cargo", *cls.RECORDS)
        frames = hashlib.sha256(shell.read("cargo", *cls.FRAMES).encode()).hexdigest()
        return cls(cls.crates(shell), cls.declarations(workspace, shell), records, frames)

    @classmethod
    def crates(cls, shell: Shell) -> dict[str, object]:
        """Return each boundary crate's rustdoc projection."""
        metadata = json.loads(shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"))
        doc = Path(metadata["target_directory"]) / "doc"
        libraries = {
            package["name"]: target["name"].replace("-", "_")
            for package in metadata["packages"]
            for target in package["targets"]
            if {"lib", "rlib", "cdylib"} & set(target["kind"])
        }
        rust: dict[str, object] = {}
        for crate, private, select in sorted(
            {entry for crates in cls.CRATES.values() for entry in crates},
            key=lambda entry: entry[0],
        ):
            flags = ("--document-private-items",) if private else ()
            shell.run(
                "cargo",
                "rustdoc",
                "-p",
                crate,
                "--lib",
                "--locked",
                "--quiet",
                "--",
                *cls.RUSTDOC,
                *flags,
            )
            document = json.loads((doc / f"{libraries[crate]}.json").read_text())
            rust[crate] = Rustdoc(document, private=private).read(select)
        return rust

    @classmethod
    def declarations(cls, workspace: Workspace, shell: Shell) -> dict[str, dict[str, str]]:
        """Return the declarations each TypeScript side's roots reach, by relative path."""
        typescript: dict[str, dict[str, str]] = {}
        for name, roots in cls.DECLARATIONS.items():
            with workspace.temporary("embedded-contract-") as out:
                shell.run(
                    workspace.bin("tsc"),
                    *cls.TSC,
                    "--rootDir",
                    ".",
                    "--outDir",
                    out,
                    *roots,
                    cwd=workspace.package,
                )
                reached: dict[str, str] = json.loads(shell.read("node", cls.REACH, out, *roots))
                typescript[name] = {
                    path: text
                    for path, text in sorted(reached.items())
                    if not cls.GENERATED.search(path)
                }
        return typescript
