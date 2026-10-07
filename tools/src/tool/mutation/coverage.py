from dataclasses import dataclass
import json
import shutil
from typing import TYPE_CHECKING, ClassVar, Self

from tool.core.error import FailureError
from tool.core.fingerprint import Fingerprint
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping
    from pathlib import Path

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
    ENV: ClassVar[str] = "EMBEDDED_COVERAGE"
    TIMES: ClassVar[str] = "times.json"

    @classmethod
    def key(cls, workspace: Workspace, shell: Shell) -> str:
        """Name this tree's coverage: any change to the package or the crates maps it again."""
        return Fingerprint.open(shell, workspace.root).of(*cls.INPUTS)

    @classmethod
    def lane(cls, workspace: Workspace, key: str, lane: str) -> Path:
        """Empty and return the directory `lane`'s run under `key` writes its coverage to.

        Only one tree's coverage is kept: preparing a lane under a new key drops every other key's.
        A validate prepares its lanes at once, so another lane may drop the same entry first.
        """
        store = workspace.scratch / cls.STORE
        for other in store.glob("*"):
            if other.name.startswith(key):
                continue
            if other.is_dir():
                shutil.rmtree(other, ignore_errors=True)
            else:
                other.unlink(missing_ok=True)
        directory = store / key / lane
        shutil.rmtree(directory, ignore_errors=True)
        directory.mkdir(parents=True)
        return directory

    @classmethod
    def env(cls, directory: Path) -> dict[str, str]:
        return {cls.ENV: str(directory)}

    @classmethod
    def record(cls, workspace: Workspace, key: str, lane: str) -> None:
        """Mark `lane`'s run under `key` complete, keeping each test file's time from its report.

        A lane whose coverage run passed is mapped: the mutants step finds it and runs it again
        only when it is missing, so a `validate --changed` lane step that ran with coverage on
        is the mutants step's coverage pass too.
        """
        directory = workspace.scratch / cls.STORE / key / lane
        (directory / cls.TIMES).write_text(json.dumps(cls.timed(workspace, lane)))

    @classmethod
    def open(cls, workspace: Workspace, shell: Shell, lanes: Iterable[str]) -> Self:
        """Map this tree over `lanes` and every lane already mapped under its key.

        A lane no run under the key mapped runs now. Every mapped lane counts, not only the ones a
        mutated file's own lanes name: a law in any lane may execute its line, and a
        `validate --changed` maps every lane its change selects.
        """
        key = cls.key(workspace, shell)
        store = workspace.scratch / cls.STORE
        for lane in sorted(set(lanes) - cls.mapped(store / key)):
            directory = cls.lane(workspace, key, lane)
            tally = Vitest(workspace, shell).run(lane, env=cls.env(directory))
            if tally is None or tally.failed or tally.errors or tally.skipped or not tally.executed:
                raise FailureError(
                    what=f"the {lane} lane's coverage pass",
                    detail="the unmutated lane must pass to map its lines",
                )
            cls.record(workspace, key, lane)
        chosen = sorted(cls.mapped(store / key))
        kept = store / f"{key}-{'-'.join(chosen)}.json"
        if kept.is_file():
            return cls.decode(kept.read_text())
        mapped = cls.merge(store / key / lane for lane in chosen)
        kept.write_text(mapped.encode())
        return mapped

    @classmethod
    def mapped(cls, directory: Path) -> set[str]:
        """Return the lanes a run under `directory`'s key mapped whole."""
        if not directory.is_dir():
            return set()
        return {lane.name for lane in directory.iterdir() if (lane / cls.TIMES).is_file()}

    @classmethod
    def merge(cls, directories: Iterable[Path]) -> Self:
        lines: dict[str, dict[int, set[str]]] = {}
        durations: dict[str, float] = {}
        for directory in directories:
            durations |= json.loads((directory / cls.TIMES).read_text())
            for file in sorted(directory.glob("*.json")):
                if file.name == cls.TIMES:
                    continue
                ran = json.loads(file.read_text())
                for source, numbers in ran["covered"].items():
                    held = lines.setdefault(source, {})
                    for number in numbers:
                        held.setdefault(number, set()).add(ran["test"])
        return cls(
            {
                source: {number: tuple(sorted(tests)) for number, tests in held.items()}
                for source, held in lines.items()
            },
            durations,
        )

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
