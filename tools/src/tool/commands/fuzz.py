import argparse
import hashlib
import json
import re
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
HEX = re.compile(r"^(?:[0-9a-f]{2})*$", re.I)
KEY = re.compile(r"hex|frame|bytes", re.I)


def _frames(value: object, key: str, into: list[bytes]) -> None:
    """Every even-length hex string under a key that names bytes: the frames a fixture spells."""
    if isinstance(value, str):
        if KEY.search(key) and HEX.match(value):
            into.append(bytes.fromhex(value))
    elif isinstance(value, list):
        for item in value:
            _frames(item, key, into)
    elif isinstance(value, dict):
        for name, item in value.items():
            _frames(item, name, into)


def _checkpoint(frames: list[bytes]) -> bytes:
    return b"".join(struct.pack(">I", len(frame)) + frame for frame in frames)


def corpora(workspace: Workspace) -> dict[str, list[bytes]]:
    """Seeds per target, from the protocol fixtures, so every run starts from real traffic."""
    merge = workspace.root / "protocol/merge"
    seeds: list[bytes] = []
    for path in [
        *sorted((merge / "production-codec").iterdir()),
        merge / "invalid/semantic/production.json",
    ]:
        _frames(json.loads(path.read_text()), "", seeds)
    # Each semantic case and inert fixture, as the frames its groups encode to, is one admissible
    # history; its checkpoint seeds the targets that read pages and publications.
    histories: list[bytes] = []
    for name in ("cases-frames.json", "inert-frames.json"):
        for entry in json.loads((merge / name).read_text()).values():
            groups = entry.get("groups") or []
            if groups:
                frames = [bytes.fromhex(frame) for frame in groups]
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
    seeds = corpora(workspace)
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
        "cargo-fuzz a codec or admission target, seeded from protocol/merge.",
        _run,
    )
    parser.add_argument("target", nargs="?", default="all", choices=[*TARGETS, "all"])
    parser.add_argument("seconds", nargs="?", type=int, default=60)
