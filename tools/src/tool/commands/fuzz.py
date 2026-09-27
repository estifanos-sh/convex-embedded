from enum import StrEnum
import hashlib
import struct
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.core.budget import Budget
from tool.core.choice import Choice
from tool.core.command import Command
from tool.core.error import FailureError
from tool.core.table import Table

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Target(StrEnum):
    DECODE_GROUP = "decode_group"
    UPDATE_DECODE = "update_decode"
    ADMISSION = "admission"
    CHECKPOINT_PAGE = "checkpoint_page"
    CROSS_INDEX = "cross_index"
    DEVICE_RESTORE = "device_restore"
    VALUE_DECODE = "value_decode"
    ALL = "all"


class Fuzz(Command):
    name = "fuzz"
    summary = "Fuzz a codec or admission target from the drawn histories."
    panel = "Check and test"
    examples = (
        ("tool fuzz", "every target for a minute each"),
        ("tool fuzz admission 600", "one target for ten minutes"),
    )

    TARGETS: ClassVar[tuple[str, ...]] = tuple(target for target in Target if target != "all")
    SECONDS: ClassVar[int] = 60

    @Command.line
    def run(
        self,
        target: Annotated[
            Target,
            typer.Argument(
                metavar="TARGET",
                click_type=Choice("target", Target),
                help=f"One of {', '.join(Target)}.",
            ),
        ] = Target.ALL,
        seconds: Annotated[
            int,
            typer.Argument(metavar="SECONDS", help="How long each target runs.", min=1),
        ] = SECONDS,
    ) -> None:
        with (
            Budget.open(self.shell.env).acquire(self.shell, "fuzz") as leased,
            Budget.open(leased.env).jobserver.acquire(leased, "fuzz") as built,
        ):
            ran = self.fuzz(built, target, seconds)
        self.output.table(self.findings(ran))
        crashed = [name for name, _, code in ran if code != 0]
        if crashed:
            raise FailureError(
                what=f"fuzzing {', '.join(crashed)}",
                detail="fix each crash, then pin its input as an example in the law it breaks",
            )

    def findings(self, ran: list[tuple[str, int, int]]) -> Table:
        """Each target's corpus and crashes: a crash is a finding, kept under `artifacts/`."""
        fuzz = self.workspace.root / "crates/fuzz"
        rows = []
        for target, seeds, _ in ran:
            corpus = sum(1 for _ in (fuzz / "corpus" / target).iterdir())
            crashes = sorted((fuzz / "artifacts" / target).glob("crash-*"))
            rows.append(
                (
                    (target, "label"),
                    (str(seeds), "dim"),
                    (f"{corpus:,}", ""),
                    (str(len(crashes)), "fail" if crashes else "ok"),
                    (str(crashes[-1].relative_to(self.workspace.root)) if crashes else "", "fail"),
                ),
            )
        return Table(
            ("target", "seeds", "corpus", "findings", "latest"),
            tuple(rows),
            right=frozenset({1, 2, 3}),
            wide=4,
        )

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

    def fuzz(self, shell: Shell, target: str, seconds: int) -> list[tuple[str, int, int]]:
        """Fuzz `target` (or every one) for `seconds` each.

        Return each target with its seed count and cargo-fuzz's exit status: a crash fails only
        its own target, so every target still runs.
        """
        targets = self.TARGETS if target == "all" else (target,)
        seeds = self.corpora(shell)
        fuzz = self.workspace.root / "crates/fuzz"
        ran = []
        for each in targets:
            corpus = fuzz / "corpus" / each
            corpus.mkdir(parents=True, exist_ok=True)
            for seed in seeds[each]:
                (corpus / hashlib.sha1(seed, usedforsecurity=False).hexdigest()).write_bytes(seed)
            code = shell.run(
                "cargo",
                "fuzz",
                "run",
                "--fuzz-dir",
                fuzz,
                each,
                "--",
                f"-max_total_time={seconds}",
                "-rss_limit_mb=4096",
                check=False,
            )
            ran.append((each, len(seeds[each]), code))
        return ran
