import argparse
import hashlib
import struct

from tool.core.budget import Budget
from tool.core.command import Commands, command
from tool.core.shell import Shell
from tool.core.workspace import Workspace

TARGETS = (
    "decode_group",
    "update_decode",
    "admission",
    "checkpoint_page",
    "cross_index",
    "device_restore",
)


def _checkpoint(frames: list[bytes]) -> bytes:
    return b"".join(struct.pack(">I", len(frame)) + frame for frame in frames)


def corpora(workspace: Workspace, shell: Shell) -> dict[str, list[bytes]]:
    """Seeds per target: the fixed drawn set of histories, authored in Rust."""
    seeds: list[bytes] = []
    # Each drawn history is admissible: its frames seed the decoders, and its checkpoint seeds the
    # targets that read pages and publications.
    drawn = shell.read(
        "cargo", "run", "-q", "-p", "merge", "--features", "testkit", "--example", "drawn"
    )
    histories: list[bytes] = []
    for line in drawn.splitlines():
        frames = [bytes.fromhex(frame) for frame in line.split()]
        if frames:
            seeds += frames
            histories.append(_checkpoint(frames))
    indexed = [b"\0\0\0" + history for history in histories]
    return {
        target: {
            "checkpoint_page": seeds + histories,
            "cross_index": indexed,
            "device_restore": indexed,
        }.get(target, seeds)
        for target in TARGETS
    }


def _run(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    with (
        Budget.open(shell.env).acquire(shell, "fuzz") as leased,
        Budget.open(leased.env).jobserver.acquire(leased, "fuzz") as built,
    ):
        _fuzz(args, workspace, built)


def _fuzz(args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
    targets = TARGETS if args.target == "all" else (args.target,)
    seeds = corpora(workspace, shell)
    fuzz = workspace.root / "crates/fuzz"
    for target in targets:
        corpus = fuzz / "corpus" / target
        corpus.mkdir(parents=True, exist_ok=True)
        for seed in seeds[target]:
            (corpus / hashlib.sha1(seed).hexdigest()).write_bytes(seed)
        shell.run(
            "cargo",
            "fuzz",
            "run",
            "--fuzz-dir",
            fuzz,
            target,
            "--",
            f"-max_total_time={args.seconds}",
            "-rss_limit_mb=4096",
        )


def register(commands: Commands) -> None:
    parser = command(
        commands,
        "fuzz",
        "cargo-fuzz a codec or admission target, seeded from the codec vectors and drawn histories.",
        _run,
    )
    parser.add_argument("target", nargs="?", default="all", choices=[*TARGETS, "all"])
    parser.add_argument("seconds", nargs="?", type=int, default=60)
