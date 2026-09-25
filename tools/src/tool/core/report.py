from collections.abc import Callable
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from dataclasses import asdict, dataclass, field
import json
import threading
import time
import traceback
from typing import TYPE_CHECKING

from tool.core.error import ToolError
from tool.core.outcome import Outcome
from tool.core.shell import Shell
from tool.core.verdicts import Verdict

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping
    from concurrent.futures import Future
    from pathlib import Path

    from tool.core.tally import Tally
    from tool.core.verdicts import Verdicts

type Body = Callable[[Shell], Outcome | None]


@dataclass(frozen=True, slots=True)
class Step:
    name: str
    ok: bool
    seconds: float
    log: str | None
    tally: Tally | None
    problems: tuple[str, ...]
    # Skipped because its inputs are unchanged since it last passed; `seconds` is that run's.
    cached: bool = False

    def line(self) -> str:
        status = "hit " if self.cached else "ok  " if self.ok else "FAIL"
        tests = ""
        if self.tally is not None:
            tally = self.tally
            tests = f"  {tally.executed} run, {tally.failed} failed, {tally.skipped} skipped"
        return f"{status} {self.name:<12} {self.seconds:7.1f}s{tests}"


@dataclass
class Report:
    """One validation run: every step, written as `report.json` and `summary.txt`."""

    name: str
    directory: Path
    steps: list[Step] = field(default_factory=list)
    lock: threading.Lock = field(default_factory=threading.Lock, repr=False, compare=False)

    @classmethod
    def open(cls, name: str, directory: Path) -> Report:
        directory.mkdir(parents=True, exist_ok=True)
        return cls(name, directory)

    def run(
        self,
        bodies: Mapping[str, Body],
        shell: Shell,
        needs: Mapping[str, tuple[str, ...]] | None = None,
        cache: tuple[Verdicts, Callable[[str], str | None]] | None = None,
        *,
        refresh: bool = False,
    ) -> None:
        """Run each body as a step, its output logged to the step's own file.

        A step starts once every step it needs has passed, so independent steps run at once; the
        budget, the jobserver and the `dist` lock bound what they do concurrently. A step whose
        dependency failed is recorded as failed without running. With `cache`, a step whose input
        key, taken when the step would start (after the steps it needs), matches the verdict of its
        last pass is recorded as a hit without running; with `refresh`, every step runs and its
        verdict is still recorded.
        """
        graph = {
            name: tuple(n for n in (needs or {}).get(name, ()) if n in bodies) for name in bodies
        }
        order = list(bodies)
        pending = dict.fromkeys(order)
        keys: dict[str, str | None] = {}
        running: dict[Future[Step], str] = {}
        with ThreadPoolExecutor(max_workers=len(order) or 1) as pool:
            while pending or running:
                for name in [n for n in order if n in pending]:
                    blocked = [n for n in graph[name] if n in pending or n in running.values()]
                    if blocked:
                        continue
                    del pending[name]
                    failed = [n for n in graph[name] if not self.passed(n)]
                    if failed:
                        self.record(
                            name,
                            0.0,
                            None,
                            Outcome(problems=(f"needs {', '.join(failed)}",)),
                        )
                        continue
                    keys[name] = None if cache is None else cache[1](name)
                    if cache is not None and not refresh and self.hit(name, cache[0], keys[name]):
                        continue
                    shell.output.step(name)
                    body = bodies[name]
                    running[
                        pool.submit(self.step, name, lambda log, body=body: body(shell.logged(log)))
                    ] = name
                if not running:
                    continue
                done, _ = wait(running, return_when=FIRST_COMPLETED)
                for future in done:
                    del running[future]
                    step = future.result()
                    shell.output.progress(step.line())
                    if cache is not None:
                        self.remember(step, cache[0], keys.get(step.name))
        self.steps.sort(
            key=lambda step: order.index(step.name) if step.name in order else len(order),
        )
        self.write()

    def hit(self, name: str, verdicts: Verdicts, key: str | None) -> bool:
        verdict = None if key is None else verdicts.read(name, key)
        if verdict is None:
            return False
        step = Step(
            name,
            ok=True,
            seconds=verdict.seconds,
            log=None,
            tally=verdict.tally,
            problems=(),
            cached=True,
        )
        with self.lock:
            self.steps.append(step)
            self.write()
        return True

    def remember(self, step: Step, verdicts: Verdicts, key: str | None) -> None:
        if step.ok and key is not None:
            verdicts.write(step.name, Verdict(key, step.seconds, step.tally))

    def passed(self, name: str) -> bool:
        return any(step.name == name and step.ok for step in self.steps)

    def step(self, name: str, body: Callable[[Path], Outcome | None]) -> Step:
        log = self.directory / f"{name}.txt"
        log.write_text("")
        started = time.monotonic()
        try:
            outcome = body(log) or Outcome()
        except ToolError as failure:
            outcome = Outcome(problems=(str(failure),))
        except Exception as crash:  # noqa: BLE001 -- a crashing step fails itself, never the run
            outcome = Outcome(problems=(f"{type(crash).__name__}: {crash}",))
            with log.open("a") as out:
                out.write("".join(traceback.format_exception(crash)))
        return self.record(name, round(time.monotonic() - started, 1), str(log), outcome)

    def record(self, name: str, seconds: float, log: str | None, outcome: Outcome) -> Step:
        step = Step(name, outcome.ok, seconds, log, outcome.tally, outcome.problems)
        with self.lock:
            self.steps.append(step)
            self.write()
        return step

    @property
    def ok(self) -> bool:
        return all(step.ok for step in self.steps)

    def summary(self) -> str:
        lines = [f"{self.name}: {'ok' if self.ok else 'FAILED'}"]
        for step in self.steps:
            lines.append(step.line())
            lines.extend(f"     {problem}" for problem in self.clip(step.problems, 5))
            if step.tally is not None:
                lines.extend(f"     - {failure}" for failure in self.clip(step.tally.failures, 20))
        return "\n".join(lines) + "\n"

    @staticmethod
    def clip(items: Iterable[str], limit: int) -> list[str]:
        listed = list(items)
        return listed[:limit] + ([f"... {len(listed) - limit} more"] if len(listed) > limit else [])

    def write(self) -> None:
        document = {
            "name": self.name,
            "ok": self.ok,
            "steps": [asdict(step) for step in self.steps],
        }
        (self.directory / "report.json").write_text(json.dumps(document, indent=2) + "\n")
        (self.directory / "summary.txt").write_text(self.summary())
