import json
import re
from typing import TYPE_CHECKING, ClassVar, override

from tool.core.budget import Budget, Lease
from tool.core.command import Command
from tool.core.error import FailureError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace
    from pathlib import Path


class Mutants(Command):
    name = "mutants"
    CONTRACT: ClassVar[str] = "crates/storage/src/contract.rs"
    FORK: ClassVar[str] = "heads(::@ & ::default@)"
    summary = (
        "cargo-mutants over the working-copy change (`jj diff`, written to target/change.diff), or "
        "whole files with --file, each mutant judged by its own crate's tests, survivors again by "
        "merge and storage together, and what survives both by their cost and bench binaries too. "
        "Holds --jobs budget slots (default: half). Assumes green tests (the baseline is skipped). "
        "Trailing arguments go to cargo-mutants."
    )
    passthrough = True
    # cargo-mutants exits 2 when a mutant survived and 3 when the only failures were timeouts.
    SURVIVED = 2
    TIMED_OUT = 3
    # A tree copy builds merge and storage cold, about what six incremental mutant builds in the
    # warm checkout cost; each copy gets this many of the lease's cores.
    COPY_CORES = 3
    # Each pass judges only what the one before missed. A mutant is judged by its own crate's
    # tests first, so a merge mutant rebuilds only merge; then with storage, whose corpus
    # exercises merge's admission; and last with the cost and bench binaries too, whose work
    # counters take minutes in a debug build, so only a mutant every other test missed pays them.
    STORAGE: ClassVar[tuple[str, ...]] = ("--test-package", "merge", "--test-package", "storage")
    PASSES: ClassVar[tuple[tuple[str, tuple[str, ...]], ...]] = (
        ("mutants", ()),
        ("mutants", STORAGE),
        ("mutants-cost", STORAGE),
    )

    @classmethod
    @override
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("--file", action="append", help="score this file instead of the diff")
        parser.add_argument(
            "--jobs",
            type=int,
            help="budget slots to hold (default: half the budget's slots)",
        )

    @override
    def run(self, args: Namespace) -> None:
        if args.file:
            files = [arg for file in args.file for arg in ("-f", file)]
            self.score(files, args.args, args.jobs)
        else:
            self.diff(args.args, args.jobs)

    def change(self) -> Path:
        """Write this checkout's change to `target/change.diff`.

        Affected tests and mutants read it.
        """
        path = self.workspace.root / "target/change.diff"
        path.parent.mkdir(exist_ok=True)
        path.write_text(self.relevant(self.shell.read("jj", "diff", "--git", *self.lane())))
        return path

    def lane(self) -> tuple[str, ...]:
        """Return the `jj diff` range of this checkout's change.

        A lane keeps its work in described commits under an empty working copy, so its change is
        everything since it forked from the integration checkout; there, it is the working copy.
        """
        fork = self.shell.read("jj", "log", "--no-graph", "-r", self.FORK, "-T", "change_id")
        head = self.shell.read("jj", "log", "--no-graph", "-r", "@", "-T", "change_id")
        return () if fork.strip() == head.strip() else ("--from", self.FORK)

    @classmethod
    def relevant(cls, patch: str) -> str:
        """Drop a generated contract file whose only changes are rotated contract IDs.

        `tool generate` rewrites those digests after any declaration change, and the contract
        step checks them; they cannot fail a Rust test or a mutant, so they select none.
        """
        sections = re.split(r"(?m)^(?=diff --git )", patch)
        return "".join(
            section
            for section in sections
            if not (
                section.startswith(f"diff --git a/{cls.CONTRACT} ")
                and all(
                    "sha256:" in line
                    for line in section.splitlines()
                    if line[:1] in "+-" and not line.startswith(("+++", "---"))
                )
            )
        )

    def diff(self, extra: list[str] | None = None, jobs: int | None = None) -> None:
        patch = self.change()
        if not re.search(r"^diff --git a/crates/\S+\.rs ", patch.read_text(), re.MULTILINE):
            self.shell.say("No Rust source changed in the working-copy change.")
            return
        self.score(["--in-diff", str(patch)], extra or [], jobs)

    def score(self, scope: list[str], extra: list[str], jobs: int | None = None) -> None:
        """Score `scope`, assuming its tests are green: `tool verify` runs them first.

        It holds `jobs` of the budget's slots, half by default, so other lanes keep testing; the
        jobserver bounds its builds.
        """
        budget = Budget.open(self.shell.env)
        slots = jobs or max(1, budget.slots // 2)
        with (
            budget.acquire(self.shell, "mutants", slots=slots) as leased,
            budget.jobserver.acquire(leased, "mutants") as built,
        ):
            Mutants(self.workspace, built, self.output).judge(scope, extra)

    def judge(self, scope: list[str], extra: list[str]) -> None:
        shell = self.shell
        # sccache refuses CARGO_INCREMENTAL, but `build.incremental` reaches only workspace crates,
        # so dependencies still come from the cache and a mutant rebuilds in seconds.
        mutants = shell.with_env({"CARGO_BUILD_INCREMENTAL": "true"})
        # With nothing to mutate in a diff, cargo-mutants prints no JSON at all rather than `[]`.
        listed = mutants.read("cargo", "mutants", "--list", "--json", *scope).strip()
        count = len(json.loads(listed)) if listed else 0
        if count == 0:
            shell.say("No mutants in scope.")
            return
        # A small change is scored in place, a larger one across copies, so the test phase does not
        # starve the builds. Every copy's cargo draws its build jobs from the jobserver; the lease
        # bounds the copies' test threads.
        lease = Lease.decode(shell.env)
        cores = lease.cores if lease else 1
        copies = max(1, cores // self.COPY_CORES)
        placement = ["--in-place"] if count <= copies else ["--jobs", str(copies)]
        mutants = mutants.with_env({"NEXTEST_TEST_THREADS": str(max(1, cores // copies))})
        shell.say(f"{count} mutants, {'in place' if count <= copies else f'{copies} copies'}")

        def run(profile: str, *judge: str) -> int:
            return mutants.run(
                "cargo",
                "mutants",
                *placement,
                "--baseline",
                "skip",
                "--timeout",
                "120",
                "--build-timeout",
                "600",
                "--output",
                "target",
                *judge,
                *extra,
                *scope,
                env={"NEXTEST_PROFILE": profile},
                check=False,
            )

        status = self.SURVIVED
        chosen: list[str] = []
        for profile, packages in self.PASSES:
            status = run(profile, *packages, *chosen)
            if status != self.SURVIVED:
                break
            # One mutant a line; its name has spaces.
            missed = (self.workspace.root / "target/mutants.out/missed.txt").read_text()
            missed = missed.splitlines()
            chosen = [arg for name in missed for arg in ("--re", f"^{re.escape(name)}$")]
        # A mutant that runs the suite past the timeout (an unbounded loop) was detected, not
        # missed.
        if status == self.TIMED_OUT:
            shell.say("Every surviving mutant timed out; see target/mutants.out/timeout.txt.")
            status = 0
        if status != 0:
            raise FailureError(
                what="cargo mutants",
                code=status,
                detail="see target/mutants.out/missed.txt",
            )
