from dataclasses import dataclass
import json
import shutil
from typing import TYPE_CHECKING, ClassVar, Self

from tool.core.error import FailureError
from tool.core.fingerprint import Fingerprint
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.mutation.mutant import Mutant


@dataclass(frozen=True, slots=True)
class Coverage:
    """Which test files execute each line of the package's sources, and how long each runs.

    One pass of the lanes with V8's precise coverage per test file
    (`tests/testkit/coverage.setup.ts`) maps every executed source line to the test files that ran
    it, so a mutant is judged by exactly the tests that execute its line: a law that reaches the
    line through any number of sources judges it, and no test that never runs it is paid for. The
    map is kept by the tree's inputs and the lanes, so an unchanged tree maps once.
    """

    # Package-relative source path to line to the package-relative test files that ran it.
    lines: Mapping[str, Mapping[int, tuple[str, ...]]]
    # Package-relative test file to the seconds its unmutated run took under coverage.
    durations: Mapping[str, float]

    INPUTS: ClassVar[tuple[str, ...]] = ("packages/embedded/", "crates/")
    STORE: ClassVar[str] = "mutants/ts/coverage"

    @classmethod
    def open(cls, workspace: Workspace, shell: Shell, lanes: Iterable[str]) -> Self:
        """Map `lanes` over this tree, by one coverage pass unless a map for it is kept."""
        chosen = tuple(sorted(set(lanes)))
        key = Fingerprint.open(shell, workspace.root).of(*cls.INPUTS)
        store = workspace.scratch / cls.STORE
        kept = store / f"{key}-{'-'.join(chosen)}.json"
        if kept.is_file():
            return cls.decode(kept.read_text())
        raw = store / "raw"
        shutil.rmtree(raw, ignore_errors=True)
        durations: dict[str, float] = {}
        for lane in chosen:
            tally = Vitest(workspace, shell).run(lane, env={"EMBEDDED_COVERAGE": str(raw)})
            if tally is None or tally.failed or tally.errors or tally.skipped or not tally.executed:
                raise FailureError(
                    what=f"the {lane} lane's coverage pass",
                    detail="the unmutated lane must pass to map its lines",
                )
            durations |= cls.timed(workspace, lane)
        lines: dict[str, dict[int, set[str]]] = {}
        for file in sorted(raw.glob("*.json")) if raw.is_dir() else ():
            ran = json.loads(file.read_text())
            for source, numbers in ran["covered"].items():
                held = lines.setdefault(source, {})
                for number in numbers:
                    held.setdefault(number, set()).add(ran["test"])
        mapped = cls(
            {
                source: {number: tuple(sorted(tests)) for number, tests in held.items()}
                for source, held in lines.items()
            },
            durations,
        )
        store.mkdir(parents=True, exist_ok=True)
        kept.write_text(mapped.encode())
        shutil.rmtree(raw, ignore_errors=True)
        return mapped

    @staticmethod
    def timed(workspace: Workspace, lane: str) -> dict[str, float]:
        """Each test file's seconds in `lane`'s last report."""
        report = json.loads((workspace.scratch / "vitest" / f"{lane}.json").read_text())
        package = workspace.package.resolve()
        return {
            result["name"].removeprefix(f"{package}/"): (result["endTime"] - result["startTime"])
            / 1000
            for result in report.get("testResults", [])
        }

    def judges(self, mutant: Mutant) -> tuple[str, ...]:
        """Return the test files that execute any line of `mutant`'s span."""
        held = self.lines.get(mutant.path.removeprefix("packages/embedded/"), {})
        last = max(mutant.line, mutant.until[0])
        return tuple(
            sorted(
                {test for number in range(mutant.line, last + 1) for test in held.get(number, ())},
            ),
        )

    def seconds(self, tests: Iterable[str]) -> float:
        return sum(self.durations.get(test, 0.0) for test in tests)

    def encode(self) -> str:
        return json.dumps(
            {
                "lines": {
                    source: {str(number): list(tests) for number, tests in held.items()}
                    for source, held in self.lines.items()
                },
                "durations": self.durations,
            },
        )

    @classmethod
    def decode(cls, text: str) -> Self:
        data = json.loads(text)
        return cls(
            {
                source: {int(number): tuple(tests) for number, tests in held.items()}
                for source, held in data["lines"].items()
            },
            data["durations"],
        )
