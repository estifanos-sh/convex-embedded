import json
from pathlib import Path
import re
from typing import Annotated, ClassVar

import typer

from tool.commands.lane import Lane
from tool.commands.stack import Stack
from tool.core.budget import Budget, Lease
from tool.core.command import Command
from tool.core.error import FailureError, MissingError
from tool.core.scoring import Scoring
from tool.core.table import Table
from tool.core.tree import Tree
from tool.mutation.scope import Scope
from tool.mutation.typescript import Typescript


class Mutants(Command):
    name = "mutants"
    reads = False
    CONTRACT: ClassVar[str] = "crates/storage/src/contract.rs"
    FORK: ClassVar[str] = "heads(::@ & ::default@)"
    summary = "Score the change's tests with mutants, Rust or TypeScript."
    panel = "Check and test"
    passthrough = True
    examples = (
        ("tool mutants", "the working-copy change"),
        ("tool mutants --file crates/merge/src/state.rs", "one whole file"),
        ("tool mutants --missed", "what the last run missed"),
        ("tool mutants --ts", "the TypeScript change"),
        ("tool mutants --ts --file src/lib/hash.ts", "one TypeScript file"),
        ("tool mutants --jobs 6 -- --shard 1/4", "`--` hands the rest on"),
    )
    # Each pass's name in the result, in `PASSES` order.
    JUDGES: ClassVar[tuple[str, ...]] = ("own crate", "merge + storage", "cost + bench")
    VERDICTS: ClassVar[tuple[str, ...]] = ("caught", "missed", "timeout", "unviable")
    # cargo-mutants exits 0 when every mutant was caught, 2 when one was missed, and 3 when one
    # timed out, whether or not another was missed.
    SURVIVED = 2
    TIMED_OUT = 3
    JUDGED: ClassVar[frozenset[int]] = frozenset((0, SURVIVED, TIMED_OUT))
    EXAMINE: ClassVar[frozenset[str]] = frozenset(("--re", "-F"))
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

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        *,
        file: Annotated[
            list[Path] | None,
            typer.Option(
                exists=True,
                dir_okay=False,
                help="Score this whole file instead of the diff; repeatable.",
                show_default=False,
            ),
        ] = None,
        jobs: Annotated[
            int | None,
            typer.Option(help="Budget slots to hold.", show_default="half the slots", min=1),
        ] = None,
        missed: Annotated[
            bool,
            typer.Option(
                "--missed",
                help="Re-score only the mutants the last run in this checkout missed.",
            ),
        ] = False,
        ts: Annotated[
            bool,
            typer.Option(
                "--ts",
                help="Score the package's TypeScript with the `.ast-grep/mutants` rules instead.",
            ),
        ] = False,
        test: Annotated[
            list[Path] | None,
            typer.Option(
                help="With --ts, judge by this test file alone (from the package or the "
                "checkout); repeatable.",
                show_default=False,
            ),
        ] = None,
        deep: Annotated[
            bool,
            typer.Option(
                "--deep",
                help="With --ts, judge what importing tests miss by related files, then lanes.",
            ),
        ] = False,
    ) -> None:
        if ts:
            tests = tuple(self.test(each) for each in test or ())
            typescript = Typescript(self.workspace, self.shell, self.output, tests, deep=deep)
            again = typescript.survivors() if missed else None
            scope = (
                Scope.whole([self.relative(each) for each in file])
                if file
                else Scope.changed(self.patch())
            )
            typescript.settled(typescript.score(scope, jobs, missed=again))
            return
        extra = list(self.extra)
        again = self.survivors() if missed else None
        if file:
            scope = [arg for each in file for arg in ("-f", str(each))]
            self.settle(self.score(scope, extra, jobs, missed=again))
        else:
            self.settle(self.diff(extra, jobs, missed=again))

    def test(self, path: Path) -> str:
        """Return a test file named from the package or the checkout, relative to the package."""
        package = self.workspace.package.resolve()
        for found in (package / path, self.workspace.root / path):
            if found.is_file():
                return found.resolve().relative_to(package).as_posix()
        raise MissingError(what=f"test file {path} in {package} or {self.workspace.root}")

    def relative(self, path: Path) -> str:
        """Return a `--file` path as the checkout names it."""
        return path.resolve().relative_to(self.workspace.root).as_posix()

    def patch(self) -> str:
        """Return this checkout's change, as affected tests and mutants see it."""
        return self.relevant(self.shell.read("jj", "diff", "--git", *self.lane()))

    def change(self) -> Path:
        """Write this checkout's change to `target/change.diff`, where cargo-mutants reads it."""
        path = self.workspace.root / "target/change.diff"
        path.parent.mkdir(exist_ok=True)
        path.write_text(self.patch())
        return path

    def lane(self) -> tuple[str, ...]:
        """Return the `jj diff` range of this checkout's change.

        A lane's change is every commit above the base `tool lane` created it on, however much
        unlanded work that base carries. Without one it is everything since the lane forked from
        the integration checkout; there, it is the working copy.
        """
        start = self.base() or self.one(self.FORK)
        return () if start == self.one("@") else ("--from", self.landed(start))

    def base(self) -> str | None:
        """Return the commit this lane was created on, while it is still below the lane."""
        names = self.shell.read("jj", "log", "--no-graph", "-r", "@", "-T", "working_copies")
        lanes = [name.removesuffix("@") for name in names.split() if name != "default@"]
        if not lanes:
            return None
        bookmark = Lane.bookmark(lanes[0])
        named = f'present(bookmarks(exact:"{bookmark}"))'
        if not self.one(named):
            self.output.warning(
                f"mutants: no {bookmark} records this lane's base (it was abandoned, or the lane "
                "predates it); the change is everything since the fork with default@",
            )
            return None
        below = self.one(f"({named}) & ::@")
        if not below:
            self.output.warning(
                f"mutants: {bookmark} is no longer below @; the change is everything since the "
                "fork with default@",
            )
            return None
        return below

    def landed(self, fork: str) -> str:
        """Return the lane's last commit that the integration checkout already holds.

        `tool stack` copies a commit another workspace builds on, so a lane started on work that
        has since landed still sits on the original, and its fork with the integration checkout
        is below that work; a diff from there would score the landed work as the lane's. A lane
        commit holds when a commit landed since the fork has its description and patch, as
        `tool stack` recognises its own copies.
        """
        stack = Stack(self.workspace, self.shell, self.output)
        since: dict[str, list[str]] = {}
        for line in self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "-r",
            f"{fork}..default@",
            "-T",
            'commit_id ++ " " ++ json(description) ++ "\\n"',
        ).splitlines():
            commit, text = line.split(" ", 1)
            since.setdefault(json.loads(text), []).append(commit)
        for commit in self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "--reversed",
            "-r",
            f"({fork}::@) ~ {fork}",
            "-T",
            'commit_id ++ "\\n"',
        ).split():
            patch = stack.patch(commit)
            if not any(
                stack.patch(copy) == patch for copy in since.get(stack.description(commit), [])
            ):
                break
            fork = commit
        return fork

    def one(self, revset: str) -> str:
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", "commit_id").strip()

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

    def diff(
        self,
        extra: list[str] | None = None,
        jobs: int | None = None,
        *,
        missed: tuple[str, ...] | None = None,
    ) -> Scoring | None:
        patch = self.change()
        if not re.search(r"^diff --git a/crates/\S+\.rs ", patch.read_text(), re.MULTILINE):
            self.shell.say("No Rust source changed in the working-copy change.")
            return None
        return self.score(["--in-diff", str(patch)], extra or [], jobs, missed=missed)

    def survivors(self) -> tuple[str, ...] | None:
        """Return the mutants the last run in this checkout missed, or `None` if none ran."""
        if not (self.workspace.root / "target/mutants.out/outcomes.json").exists():
            self.shell.say("No earlier mutants run in this checkout; scoring the whole change.")
            return None
        return tuple(self.verdicts()["missed"])

    def score(
        self,
        scope: list[str],
        extra: list[str],
        jobs: int | None = None,
        *,
        missed: tuple[str, ...] | None = None,
    ) -> Scoring | None:
        """Score `scope`, assuming its tests are green: `tool verify` runs them first.

        It holds `jobs` of the budget's slots, half by default, so other lanes keep testing; the
        jobserver bounds its builds. A small change is scored in place, a larger one across tree
        copies, so the test phase does not starve the builds; in place it holds the checkout's
        tree alone, and across copies it shares it, as their copying reads it. With `missed`, it
        scores only those mutants, or the whole scope once one of them is no longer in it.
        """
        # With nothing to mutate in a diff, cargo-mutants prints no JSON at all rather than `[]`.
        listed = self.shell.read("cargo", "mutants", "--list", "--json", *scope).strip()
        names = tuple(str(each["name"]) for each in json.loads(listed)) if listed else ()
        if not names:
            self.shell.say("No mutants in scope.")
            return None
        if missed is not None and not missed:
            self.shell.say("The last mutants run missed none; nothing to re-score.")
            return Scoring((), ())
        gone = [name for name in missed or () if name not in names]
        if gone:
            self.shell.say(
                f"{len(gone)} of the last run's missed mutants are no longer in scope, such as "
                f"{gone[0]}; scoring the whole change.",
            )
        elif missed:
            names = missed
            extra = [*self.examined(missed), *self.unexamined(extra)]
        count = len(names)
        budget = Budget.open(self.shell.env)
        slots = jobs or max(1, budget.slots // 2)
        lease = Lease.decode(self.shell.env)
        cores = lease.cores if lease else budget.cores * budget.granted(slots)
        copies = max(1, cores // self.COPY_CORES)
        tree = Tree.open(self.workspace)
        hold = (
            tree.write(self.shell, "mutants in place")
            if count <= copies
            else tree.read(self.shell, "mutants in copies")
        )
        with (
            hold as held,
            budget.acquire(held, "mutants", slots=slots) as leased,
            budget.jobserver.acquire(leased, "mutants") as built,
        ):
            missed = Mutants(self.workspace, built, self.output).judge(scope, extra, count, copies)
        return Scoring(names, missed)

    def settle(self, scoring: Scoring | None) -> None:
        """Fail a run that left a mutant every pass missed."""
        if scoring is not None and scoring.missed:
            raise FailureError(
                what="cargo mutants",
                code=self.SURVIVED,
                detail="see target/mutants.out/missed.txt",
            )

    def judge(
        self,
        scope: list[str],
        extra: list[str],
        count: int,
        copies: int,
    ) -> tuple[str, ...]:
        shell = self.shell
        # sccache refuses CARGO_INCREMENTAL, but `build.incremental` reaches only workspace crates,
        # so dependencies still come from the cache and a mutant rebuilds in seconds. Every copy's
        # cargo draws its build jobs from the jobserver; the lease bounds the copies' test threads.
        lease = Lease.decode(shell.env)
        cores = lease.cores if lease else 1
        placement = ["--in-place"] if count <= copies else ["--jobs", str(copies)]
        mutants = shell.with_env(
            {
                "CARGO_BUILD_INCREMENTAL": "true",
                "NEXTEST_TEST_THREADS": str(max(1, cores // copies)),
            },
        )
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
                *scope,
                *judge,
                env={"NEXTEST_PROFILE": profile},
                check=False,
            )

        # cargo-mutants examines the union of every `--re`, so a later pass drops the caller's
        # and names the survivors alone; they already passed the caller's `--exclude-re`.
        narrowed = self.unexamined(extra)
        chosen: list[str] = [*extra]
        judged: list[tuple[str, dict[str, list[str]]]] = []
        for (profile, packages), judge in zip(self.PASSES, self.JUDGES, strict=True):
            status = run(profile, *packages, *chosen)
            verdicts = self.verdicts()
            # Exit 3 means some mutant timed out, whether or not others were missed, so the
            # verdicts come from `mutants.out`; a status without verdicts is a failed run.
            if status not in self.JUDGED or (status == self.SURVIVED and not verdicts["missed"]):
                raise FailureError(
                    what="cargo mutants",
                    code=status,
                    detail="see target/mutants.out/debug.log",
                )
            judged.append((judge, verdicts))
            if not verdicts["missed"]:
                break
            chosen = [*self.examined(verdicts["missed"]), *narrowed]
        self.output.table(self.table(judged))
        # A mutant that runs the suite past the timeout cannot be told from one that loops
        # forever, which the tests detect; it counts as caught and is listed, so a slow test can
        # be found.
        for name in (name for _, verdicts in judged for name in verdicts["timeout"]):
            self.output.result(f"  timeout  {name}")
        missed = tuple(judged[-1][1]["missed"])
        for name in missed:
            self.output.result(f"  missed  {name}")
        return missed

    @classmethod
    def examined(cls, names: tuple[str, ...] | list[str]) -> list[str]:
        """Name exactly these mutants to cargo-mutants; a name has spaces."""
        return [arg for name in names for arg in ("--re", f"^{re.escape(name)}$")]

    @classmethod
    def unexamined(cls, extra: list[str]) -> list[str]:
        """Drop every `--re` (`-F`) from the caller's arguments before cargo test's `--`."""
        kept: list[str] = []
        rest = iter(extra)
        for arg in rest:
            if arg == "--":
                kept.extend((arg, *rest))
            elif arg in cls.EXAMINE:
                next(rest, None)
            elif not arg.startswith(("--re=", "-F")):
                kept.append(arg)
        return kept

    def verdicts(self) -> dict[str, list[str]]:
        """Read the last pass's mutants by verdict from cargo-mutants' `mutants.out`."""
        out = self.workspace.root / "target/mutants.out"
        return {
            verdict: (out / f"{verdict}.txt").read_text().splitlines()
            if (out / f"{verdict}.txt").exists()
            else []
            for verdict in self.VERDICTS
        }

    @classmethod
    def table(cls, judged: list[tuple[str, dict[str, list[str]]]]) -> Table:
        """Each pass's verdicts: a pass judges only what the one before it missed."""
        styles = {"caught": "ok", "missed": "fail", "timeout": "warn", "unviable": "dim"}
        rows = tuple(
            (
                (judge, "label"),
                (str(sum(len(names) for names in verdicts.values())), ""),
                *(
                    (str(len(verdicts[verdict])), styles[verdict] if verdicts[verdict] else "dim")
                    for verdict in cls.VERDICTS
                ),
            )
            for judge, verdicts in judged
        )
        return Table(
            ("judged by", "mutants", *cls.VERDICTS),
            rows,
            right=frozenset(range(1, 2 + len(cls.VERDICTS))),
        )
