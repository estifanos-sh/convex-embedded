from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import json
import time
from typing import TYPE_CHECKING, ClassVar

from tool.commands.build import Build
from tool.core.budget import Budget, Lease
from tool.core.dist import Dist
from tool.core.error import FailureError
from tool.core.scoring import Scoring
from tool.core.table import Table
from tool.core.tree import Tree
from tool.mutation.catalog import Catalog
from tool.mutation.copy import Copy
from tool.mutation.equivalents import Equivalents
from tool.mutation.importers import Importers
from tool.mutation.judge import Judge
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.mutation.equivalents import Equivalence
    from tool.mutation.mutant import Mutant
    from tool.mutation.scope import Scope


@dataclass(frozen=True, slots=True)
class Typescript:
    """Scores the package's TypeScript change, or whole files, with the ast-grep mutation rules.

    Each mutant is judged in a copy of the tree (`Copy`), one copy per budget slot it holds, by
    the Node vitest lanes `Vitest.affected` selects for its file, narrowed to the test files that
    import the mutated file (`Importers`): a mutant only a distant test catches is not covered by
    its file's own tests, so it is missed. A file no test imports is judged by what `vitest
    related` reaches instead, and a judging run that executes no test is an error, never a
    verdict. Named `tests` judge in their place. A `deep` run judges what that missed again by
    what `vitest related` reaches, then by the whole lanes, each pass only what the one before it
    missed; those passes run every test file a widely imported source reaches, so they are never
    the default. The verdicts, and each pass's, are kept under `target/tool/mutants/ts/`.
    """

    workspace: Workspace
    shell: Shell
    output: Output
    tests: tuple[str, ...] = ()
    deep: bool = False

    REPORT: ClassVar[str] = "target/tool/mutants/ts"
    # A file's passes judge by its importing tests, then related files, then whole lanes, and a
    # file no test imports starts at related files, so a pass is named by its place alone.
    JUDGES: ClassVar[tuple[str, ...]] = ("pass 1", "pass 2", "pass 3")
    # A run past this many times its unmutated run's length, plus the margin, is stopped: a hang
    # guard, never a measurement.
    PATIENCE: ClassVar[int] = 3
    MARGIN: ClassVar[float] = 60.0

    @property
    def report(self) -> Path:
        directory = self.workspace.root / self.REPORT
        directory.mkdir(parents=True, exist_ok=True)
        return directory

    def survivors(self) -> tuple[str, ...] | None:
        """Return the mutants the last run in this checkout missed, or `None` if none ran."""
        missed = self.report / "missed.txt"
        if not missed.exists():
            self.shell.say("No earlier TypeScript mutants run in this checkout; scoring it all.")
            return None
        return tuple(missed.read_text().splitlines())

    def score(
        self,
        scope: Scope,
        jobs: int | None = None,
        *,
        missed: tuple[str, ...] | None = None,
    ) -> Scoring | None:
        """Score the mutants in `scope`, or only those `missed` names while all are still in it."""
        mutants = Catalog(self.workspace, self.shell).list(scope)
        if not mutants:
            self.shell.say("No TypeScript mutants in scope.")
            return None
        equivalent = self.equivalent(mutants)
        mutants = tuple(mutant for mutant in mutants if mutant.name not in equivalent)
        if not mutants:
            return self.settle((), [], equivalent)
        if missed is not None and not missed:
            self.shell.say("The last TypeScript mutants run missed none; nothing to re-score.")
            return Scoring((), ())
        names = {mutant.name for mutant in mutants}
        gone = [name for name in missed or () if name not in names]
        if gone:
            self.shell.say(
                f"{len(gone)} of the last run's missed mutants are no longer in scope, such as "
                f"{gone[0]}; scoring them all.",
            )
        elif missed:
            mutants = tuple(mutant for mutant in mutants if mutant.name in missed)
        self.build({lane for mutant in mutants for lane in self.lanes(mutant.path)})
        budget = Budget.open(self.shell.env)
        slots = jobs or max(1, budget.slots // 2)
        with Tree.open(self.workspace).read(self.shell, "TypeScript mutants copy") as reading:
            copies = [Copy.open(self.workspace) for _ in range(min(slots, len(mutants)))]
        try:
            with (
                Dist.open(self.workspace).read(reading, "TypeScript mutants") as held,
                budget.acquire(held, "TypeScript mutants", slots=len(copies)) as leased,
            ):
                lease = Lease.decode(leased.env)
                workers = max(1, (lease.cores if lease else 1) // len(copies))
                judges = [Judge(self.workspace, leased, copy, workers) for copy in copies]
                passes = self.judge(judges, mutants)
        finally:
            for copy in copies:
                copy.close()
        return self.settle(mutants, passes, equivalent)

    def equivalent(self, mutants: tuple[Mutant, ...]) -> dict[str, str]:
        """Name each mutant `Equivalents` lists, with its reason; say which entries name none."""
        equivalents = Equivalents.open(self.workspace)
        sources = {
            path: (self.workspace.root / path).read_bytes() for path in {m.path for m in mutants}
        }
        named: dict[str, str] = {}
        used: set[Equivalence] = set()
        for mutant in mutants:
            entry = equivalents.reason(mutant, sources[mutant.path])
            if entry is not None:
                named[mutant.name] = entry.reason
                used.add(entry)
        unused = [
            entry for entry in equivalents.entries if entry.file in sources and entry not in used
        ]
        for entry in unused:
            self.shell.say(
                f"{Equivalents.PATH}: no {entry.rule} mutant of {entry.file} on `{entry.line}`; "
                "drop the entry or name the line as it now reads.",
            )
        return named

    def build(self, lanes: set[str]) -> None:
        """Build what the judging lanes load, as `tool validate` builds it before them.

        That is the addon with its testkit hooks, and for the surface lane, which bundles the
        package, the WASM artifact too.
        """
        build = Build(self.workspace, self.shell, self.output)
        build.native("testkit")
        if Vitest.SURFACE in lanes:
            build.wasm()

    def lanes(self, path: str) -> tuple[str, ...]:
        """Return the Node lanes `Vitest.affected` selects for a mutated file."""
        return tuple(lane for lane in Vitest.affected([path]) if lane in Vitest.NODE)

    def ladder(self, path: str) -> tuple[tuple[str, ...], ...]:
        """Return the vitest selections that judge `path`'s mutants, one per pass, in order."""
        if self.tests:
            return (("run", *self.tests),)
        relative = path.removeprefix(f"{Copy.PACKAGE}/")
        files = Importers(self.workspace.package).of(relative)
        importing: tuple[tuple[str, ...], ...] = (("run", *files),) if files else ()
        ladder = (*importing, ("related", relative, "--run"), ("run",))
        return ladder if self.deep else ladder[:1]

    def judge(
        self,
        judges: list[Judge],
        mutants: tuple[Mutant, ...],
    ) -> list[dict[str, list[str]]]:
        """Judge every mutant pass by pass, each pass only what the one before it missed."""
        if not judges[0].typed():
            raise FailureError(
                what="tsc over the unmutated package",
                detail="every mutant would be unviable; run `uv run tool generate`, then fix "
                "what `vp check` reports",
            )
        self.shell.say(f"{len(mutants)} TypeScript mutants across {len(judges)} copies")
        ladders = {path: self.ladder(path) for path in {mutant.path for mutant in mutants}}
        passes: list[dict[str, list[str]]] = []
        remaining = list(mutants)
        for judged in range(max(len(ladder) for ladder in ladders.values())):
            due = [mutant for mutant in remaining if len(ladders[mutant.path]) > judged]
            if not due:
                break
            selections = {
                path: ladder[judged] for path, ladder in ladders.items() if len(ladder) > judged
            }
            timeouts = self.timeouts(judges[0], due, selections)
            verdicts = self.parallel(judges, due, timeouts, selections)
            passes.append(verdicts)
            (self.report / f"pass-{judged}.json").write_text(json.dumps(verdicts, indent=1) + "\n")
            remaining = [mutant for mutant in due if mutant.name in verdicts["missed"]]
        return passes

    def timeouts(
        self,
        judge: Judge,
        mutants: list[Mutant],
        selections: dict[str, tuple[str, ...]],
    ) -> dict[str, float]:
        """Time each file's unmutated run once: the patience every mutant of it gets in a pass."""
        patience: dict[str, float] = {}
        for path in sorted({mutant.path for mutant in mutants}):
            lanes = self.lanes(path)
            report = self.report / "baseline.json"
            selection = selections[path]
            began = time.monotonic()
            code, tally = judge.run(lanes, report, timeout=3_600.0, selection=selection)
            if code != 0 or tally is None or tally.failed or tally.executed == 0:
                raise FailureError(
                    what=f"the unmutated {', '.join(lanes)} lanes for {path}",
                    code=code,
                    detail=f"see {report.with_suffix('.log')}",
                )
            patience[path] = self.PATIENCE * (time.monotonic() - began) + self.MARGIN
        return patience

    def parallel(
        self,
        judges: list[Judge],
        mutants: list[Mutant],
        timeouts: dict[str, float],
        selections: dict[str, tuple[str, ...]],
    ) -> dict[str, list[str]]:
        """Judge `mutants` across the judges, each its own copy, one mutant at a time."""
        verdicts: dict[str, list[str]] = {verdict: [] for verdict in Judge.VERDICTS}
        shares = [mutants[index :: len(judges)] for index in range(len(judges))]

        def share(index: int) -> list[tuple[str, str]]:
            judge = judges[index]
            report = self.report / f"copy-{index}.json"
            return [
                (
                    mutant.name,
                    judge.judge(
                        mutant,
                        self.lanes(mutant.path),
                        report,
                        timeout=timeouts[mutant.path],
                        selection=selections[mutant.path],
                    ),
                )
                for mutant in shares[index]
            ]

        with ThreadPoolExecutor(max_workers=len(judges)) as pool:
            for judged in pool.map(share, range(len(judges))):
                for name, verdict in judged:
                    verdicts[verdict].append(name)
        return {verdict: sorted(names) for verdict, names in verdicts.items()}

    def settle(
        self,
        mutants: tuple[Mutant, ...],
        passes: list[dict[str, list[str]]],
        equivalent: dict[str, str] | None = None,
    ) -> Scoring:
        """Write the verdicts, show each pass's counts, and answer what every pass missed.

        A listed equivalent mutant was never judged: it is shown with its reason and never missed.
        """
        equivalent = equivalent or {}
        final = {
            verdict: sorted({name for judged in passes for name in judged[verdict]})
            for verdict in Judge.VERDICTS
            if verdict != "missed"
        }
        settled = {name for names in final.values() for name in names}
        final["missed"] = sorted(mutant.name for mutant in mutants if mutant.name not in settled)
        for verdict, names in final.items():
            (self.report / f"{verdict}.txt").write_text("".join(f"{name}\n" for name in names))
        (self.report / "equivalent.txt").write_text(
            "".join(f"{name}: {reason}\n" for name, reason in sorted(equivalent.items())),
        )
        scored = tuple(mutant.name for mutant in mutants) + tuple(sorted(equivalent))
        (self.report / "report.json").write_text(
            json.dumps(
                {"scored": scored, "passes": passes, **final, "equivalent": equivalent},
                indent=1,
            )
            + "\n",
        )
        if passes:
            self.output.table(self.table(passes))
        for name, reason in sorted(equivalent.items()):
            self.output.result(f"  equivalent  {name}: {reason}")
        for name in final["timeout"]:
            self.output.result(f"  timeout  {name}")
        for name in final["missed"]:
            self.output.result(f"  missed  {name}")
        return Scoring(scored, tuple(final["missed"]))

    @classmethod
    def table(cls, passes: list[dict[str, list[str]]]) -> Table:
        """Each pass's verdicts: a pass judges only what the one before it missed."""
        styles = {"caught": "ok", "missed": "fail", "timeout": "warn", "unviable": "dim"}
        rows = tuple(
            (
                (judge, "label"),
                (str(sum(len(names) for names in verdicts.values())), ""),
                *(
                    (str(len(verdicts[verdict])), styles[verdict] if verdicts[verdict] else "dim")
                    for verdict in Judge.VERDICTS
                ),
            )
            for judge, verdicts in zip(cls.JUDGES, passes, strict=False)
        )
        return Table(
            ("judged by", "mutants", *Judge.VERDICTS),
            rows,
            right=frozenset(range(1, 2 + len(Judge.VERDICTS))),
        )

    def settled(self, scoring: Scoring | None) -> None:
        """Fail a run that left a mutant every pass missed."""
        if scoring is not None and scoring.missed:
            raise FailureError(
                what="TypeScript mutants",
                detail=f"{len(scoring.missed)} missed; see {self.REPORT}/missed.txt",
            )
