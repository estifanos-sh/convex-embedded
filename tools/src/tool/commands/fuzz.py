import hashlib
import struct
from typing import TYPE_CHECKING, ClassVar, override

from tool.core.budget import Budget
from tool.core.command import Command

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.shell import Shell


class Fuzz(Command):
    name = "fuzz"
    summary = (
        "cargo-fuzz a codec or admission target, seeded from the codec vectors and drawn histories."
    )

    TARGETS: ClassVar[tuple[str, ...]] = (
        "decode_group",
        "update_decode",
        "admission",
        "checkpoint_page",
        "cross_index",
        "device_restore",
        "value_decode",
    )
    SECONDS: ClassVar[int] = 60

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("target", nargs="?", default="all", choices=[*cls.TARGETS, "all"])
        parser.add_argument("seconds", nargs="?", type=int, default=cls.SECONDS)

    @override
    def run(self, args: Namespace) -> None:
        with (
            Budget.open(self.shell.env).acquire(self.shell, "fuzz") as leased,
            Budget.open(leased.env).jobserver.acquire(leased, "fuzz") as built,
        ):
            self.fuzz(built, args.target, args.seconds)

    @staticmethod
    def checkpoint(frames: list[bytes]) -> bytes:
        return b"".join(struct.pack(">I", len(frame)) + frame for frame in frames)

    def corpora(self, shell: Shell) -> dict[str, list[bytes]]:
        """Return seeds per target: the fixed drawn set of histories, authored in Rust."""
        seeds: list[bytes] = []
        # Each drawn history is admissible: its frames seed the decoders, and its checkpoint seeds
        # the targets that read pages and publications.
        drawn = shell.read(
            "cargo",
            "run",
            "-q",
            "-p",
            "merge",
            "--features",
            "testkit",
            "--example",
            "drawn",
        )
        histories: list[bytes] = []
        for line in drawn.splitlines():
            frames = [bytes.fromhex(frame) for frame in line.split()]
            if frames:
                seeds += frames
                histories.append(self.checkpoint(frames))
        indexed = [b"\0\0\0" + history for history in histories]
        # Encoded values: an object with ascending fields, nested arrays, and every scalar tag.
        values = [
            bytes.fromhex("080201610002016201"),
            bytes.fromhex("07010700"),
            bytes.fromhex("07080001020200000000000000f03f03040501610601ff09"),
        ]
        special = {
            "checkpoint_page": seeds + histories,
            "value_decode": values + seeds,
            "cross_index": indexed,
            "device_restore": indexed,
        }
        return {target: special.get(target, seeds) for target in self.TARGETS}

    def fuzz(self, shell: Shell, target: str, seconds: int) -> None:
        targets = self.TARGETS if target == "all" else (target,)
        seeds = self.corpora(shell)
        fuzz = self.workspace.root / "crates/fuzz"
        for each in targets:
            corpus = fuzz / "corpus" / each
            corpus.mkdir(parents=True, exist_ok=True)
            for seed in seeds[each]:
                (corpus / hashlib.sha1(seed, usedforsecurity=False).hexdigest()).write_bytes(seed)
            shell.run(
                "cargo",
                "fuzz",
                "run",
                "--fuzz-dir",
                fuzz,
                each,
                "--",
                f"-max_total_time={seconds}",
                "-rss_limit_mb=4096",
            )
