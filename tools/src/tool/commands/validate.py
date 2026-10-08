import contextlib
from dataclasses import replace
from enum import StrEnum
import hashlib
from itertools import filterfalse
import json
from pathlib import Path
import re
import time
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.commands.check import Check
from tool.commands.demo import Demo
from tool.commands.generate import Generate
from tool.commands.mutants import Mutants
from tool.commands.test import Test
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.deployments import Deployments
from tool.core.error import InvalidError
from tool.core.fingerprint import Fingerprint
from tool.core.meter import Meter
from tool.core.outcome import Outcome
from tool.core.report import Report
from tool.core.scoring import Scoring
from tool.core.tally import Tally
from tool.core.tree import Tree
from tool.core.verdicts import Verdicts
from tool.mutation.coverage import Coverage
from tool.mutation.scope import Scope
from tool.mutation.typescript import Typescript
from tool.suite.private import Private
from tool.suite.rust import Rust
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from collections.abc import Callable

    from tool.core.report import Body
    from tool.core.shell import Shell


class Step(StrEnum):
    """A step `validate` can run: the full run's, then the ones only `--changed` adds."""

    INSTALL = "install"
    GENERATE = "generate"
    CONTRACT = "contract"
    FMT = "fmt"
    CHECK = "check"
    SHAPE = "shape"
    PY = "py"
    DEAD = "dead"
    CLIPPY = "clippy"
    NATIVE = "native"
    WASM = "wasm"
    WASM_TESTKIT = "wasm-testkit"
    DEPLOY = "deploy"
    RUST = "rust"
    UNIT = "unit"
    STORAGE = "storage"
    SERVER = "server"
    SURFACE = "surface"
    RUNTIME = "runtime"
    REMOTE = "remote"
    DEMO_UNIT = "demo-unit"
    COST = "cost"
    BROWSER = "browser"
    WEBKIT = "webkit"
    PAGED_CHROMIUM = "paged-chromium"
    PAGED_WEBKIT = "paged-webkit"
    SMOKE = "smoke"
    EXPO_EXPORT = "expo-export"
    DIST = "dist"
    DEMO = "demo"
    AFFECTED = "affected"
    MUTANTS = "mutants"


class Validate(Command):
    name = "validate"
    reads = False
    LANES = ("unit", "storage", "server", "surface", "runtime", "remote", "demo-unit", "cost")
    BROWSER = Test.BROWSER
    # The steps a test filter narrows: the vitest lanes and projects.
    FILTERED: ClassVar[frozenset[str]] = frozenset({*LANES, "demo", *BROWSER})
    STEPS = (
        "install",
        "generate",
        "contract",
        "fmt",
        "check",
        "shape",
        "py",
        "dead",
        "clippy",
        "native",
        "wasm",
        "wasm-testkit",
        "deploy",
        "rust",
        *LANES,
        *BROWSER,
        "smoke",
        "expo-export",
    )
    # The steps that deploy to, or test against, the shared dev and fixture deployments.
    DEPLOYED: ClassVar[frozenset[str]] = frozenset({"deploy", "remote", "demo", *BROWSER})
    # The development loop: one host build and what it proves, cached like the full run. The WASM,
    # deploy, hosted and browser steps prove the other targets and run before main moves.
    TARGETS: ClassVar[frozenset[str]] = frozenset(
        {"wasm", "wasm-testkit", "deploy", "remote", *BROWSER, "expo-export"},
    )
    DEV: ClassVar[tuple[str, ...]] = tuple(filterfalse(TARGETS.__contains__, STEPS))
    # Steps whose certifications run smaller in the development loop, so a dev pass never stands in
    # for a full one.
    CERTIFIED: ClassVar[frozenset[str]] = frozenset({"server"})
    # What each step needs to have passed first; everything else runs at once.
    NEEDS: ClassVar[dict[str, tuple[str, ...]]] = {
        "generate": ("install",),
        **dict.fromkeys(
            ("contract", "fmt", "check", "shape", "py", "dead", "clippy"),
            ("generate",),
        ),
        **dict.fromkeys(("native", "wasm", "wasm-testkit", "deploy", "rust"), ("generate",)),
        **dict.fromkeys(LANES, ("native",)),
        "remote": ("native", "deploy"),
        # The surface lane checks the packaged WASM artifact too.
        "surface": ("native", "wasm"),
        **dict.fromkeys(BROWSER, ("wasm", "wasm-testkit", "deploy")),
        "smoke": ("native",),
        # Metro bundles the package's `dist`, which the generation step builds.
        "expo-export": ("generate", "dist"),
        # The demo bundles against the package's `dist`, which the generation step builds.
        "dist": ("generate",),
        "demo": ("dist", "wasm", "deploy"),
    }
    # The tracked files a step's verdict depends on. Rust-only steps key on the Rust sources and the
    # tool; every other cached step keys on the whole tree. install, generate and deploy always run.
    RUST: ClassVar[tuple[str, ...]] = (
        "crates/",
        "tools/",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain",
        ".config/",
    )
    INPUTS: ClassVar[dict[str, tuple[str, ...]]] = {
        **dict.fromkeys(("rust", "fmt", "clippy", "native"), RUST),
        **dict.fromkeys(
            ("wasm", "wasm-testkit"),
            (*RUST, "packages/embedded/package.json", "pnpm-lock.yaml"),
        ),
        **dict.fromkeys(
            ("contract", "check", "shape", "py", "dead", *LANES, *BROWSER, "smoke", "expo-export"),
            (),
        ),
    }
    # What a whole-tree step never reads: Rust tests, benches and fuzz targets reach no artifact.
    UNREAD: ClassVar[re.Pattern[str]] = re.compile(r"crates/(fuzz/|[^/]+/(tests|benches)/)")
    # What decides which mutants a change has and how its tests judge them, but for the tests.
    MUTATED: ClassVar[tuple[str, ...]] = (
        "crates/",
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain",
        ".config/",
    )
    # Whole-tree steps that read those too: the ast-grep rules, the test layout and the docs'
    # cited tests.
    WHOLE: ClassVar[frozenset[str]] = frozenset({"shape"})
    # Steps whose output compiles the generated contract IDs in, so a rotated ID rebuilds them.
    ARTIFACTS = frozenset({"native", "wasm", "wasm-testkit"})
    # The definition of done for a lane: what its change touches, judged by the same gates CI runs,
    # with the vitest lanes it can break (`Vitest.affected`) on the artifacts they load. The lane
    # already generated, so the checks and tests run at once. Mutants run last: they assume green
    # tests, and a pass small enough to score in place rewrites the sources every other step reads,
    # where a pass in tree copies copies about 1.2 GB and builds cold each time.
    CHANGED = ("contract", "fmt", "check", "shape", "clippy", "affected", "mutants")
    # What Metro bundles into the Expo demo, or how: a change to one runs the Expo export.
    EXPORTED: ClassVar[re.Pattern[str]] = re.compile(
        r"demos/(expo|app)/|packages/embedded/(src/|package\.json$)|pnpm-",
    )
    # What fallow reads: a change here can leave a file unregistered in `.fallowrc.json` or an
    # export without a consumer, which only the dead-code gate sees.
    FALLOW: ClassVar[re.Pattern[str]] = re.compile(r"packages/|demos/|tools/")
    # The gates a landing's touched paths select beside the vitest lanes, first match wins; any
    # other path (docs, configuration) is formatting `vp check` owns.
    GATES: ClassVar[tuple[tuple[re.Pattern[str], tuple[str, ...]], ...]] = (
        (re.compile(r"tools/"), ("py", "shape", "dead")),
        (re.compile(r"crates/fuzz/"), ("fmt",)),
        (re.compile(r"crates/[^/]+/(tests|benches)/"), ("fmt", "clippy", "shape", "affected")),
        (
            re.compile(r"crates/|Cargo\.(toml|lock)$|rust-toolchain|\.config/"),
            ("contract", "fmt", "clippy", "shape", "affected"),
        ),
        (re.compile(r"\.ast-grep/|sgconfig\.yml$"), ("shape",)),
        (re.compile(r"docs/content/|packages/embedded/README\.md$"), ("check", "shape")),
        (re.compile(r"packages/embedded/src/"), ("contract", "check", "shape", "dead")),
        (
            re.compile(r"packages/|demos/|package\.json$|pnpm-|tsconfig|vite\.config"),
            ("check", "shape", "dead"),
        ),
        (re.compile(r""), ("check",)),
    )
    summary = "Run every step as a graph; skip steps whose inputs passed."
    panel = "Check and test"
    greedy = ("--only", "--skip")
    examples = (
        ("tool validate --no-deploy", "every step but the deploy"),
        ("tool validate --changed", "a lane's definition of done"),
        ("tool validate --dev", "the host-only development loop"),
        ("tool validate --only py dead", "two steps (and nothing they need)"),
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        name: Annotated[
            str | None,
            typer.Argument(metavar="NAME", help="The report's name.", show_default="a timestamp"),
        ] = None,
        *,
        changed: Annotated[
            bool,
            typer.Option(
                "--changed",
                help=(
                    "A lane's definition of done instead: the contract check, rustfmt, vp check, "
                    "clippy, the Rust tests and vitest lanes the change affects, and "
                    "cargo-mutants and the TypeScript mutation rules over the change."
                ),
            ),
        ] = False,
        dev: Annotated[
            bool,
            typer.Option("--dev", help=f"The development loop, host only: {', '.join(DEV)}."),
        ] = False,
        no_deploy: Annotated[
            bool,
            typer.Option(
                "--no-deploy",
                help="Skip the deploy step, which pushes the root and fixture deployments.",
            ),
        ] = False,
        only: Annotated[
            list[Step] | None,
            typer.Option(metavar="STEP...", help="Run only these steps.", show_default=False),
        ] = None,
        skip: Annotated[
            list[Step] | None,
            typer.Option(metavar="STEP...", help="Skip these steps.", show_default=False),
        ] = None,
        no_cache: Annotated[
            bool,
            typer.Option(
                "--no-cache",
                help="Run every step, even one whose inputs passed before; verdicts still record.",
            ),
        ] = False,
        out: Annotated[
            Path | None,
            typer.Option(help="The report directory.", show_default="target/tool/validate/NAME"),
        ] = None,
        landing: Annotated[
            str | None,
            typer.Option(
                "--landing",
                metavar="REV",
                help=(
                    "A landing's steps instead: what the diff from REV can affect, "
                    "the install and generation already done."
                ),
                show_default=False,
            ),
        ] = None,
        plan: Annotated[
            bool,
            typer.Option(
                "--plan",
                help="Print the chosen steps (JSON); run none.",
            ),
        ] = False,
        fail_fast: Annotated[
            bool,
            typer.Option(
                "--fail-fast",
                help=(
                    "Stop at the first failed step: stop the running ones and start no other. "
                    "`--landing` implies it."
                ),
            ),
        ] = False,
    ) -> Outcome:
        picked = [step.value for step in only or ()]
        dropped = [step.value for step in skip or ()]
        if changed:
            patch = self.patch()
            paths = re.findall(r"^diff --git a/\S+ b/(\S+)$", patch, re.MULTILINE)
            bodies = self.changed(Vitest.affected(paths), paths)
        elif landing is not None:
            bodies = self.landing(
                self.shell.read("jj", "diff", "--name-only", "--from", landing).split(),
            )
        else:
            bodies = self.full()
        unknown = {*dropped, *picked} - bodies.keys()
        if unknown:
            expected = f"among {', '.join(bodies)}"
            raise InvalidError(what="steps", expected=expected, received=sorted(unknown))
        skipped = {
            *dropped,
            *(["deploy"] if no_deploy else []),
            *(step for step in self.STEPS if dev and step not in self.DEV),
        }
        chosen = {step: bodies[step] for step in picked or bodies if step not in skipped}
        if changed and "mutants" in chosen and Scope.changed(patch).paths:
            key = Coverage.key(self.workspace, self.shell)
            chosen = {
                step: self.covered(step, key) if step in Vitest.NODE else body
                for step, body in chosen.items()
            }
        needs = (
            {**self.NEEDS, "mutants": tuple(chosen.keys() - {"mutants"})} if changed else self.NEEDS
        )
        if plan:
            self.output.result(json.dumps({"steps": list(chosen)}))
            return Outcome()
        scope = "validate --changed" if changed else "land" if landing else "validate"
        stop = fail_fast or landing is not None
        report = self.execute(
            chosen,
            needs,
            scope,
            name,
            out,
            refresh=no_cache,
            dev=dev,
            stop=stop,
        )
        return Outcome(
            problems=()
            if report.ok
            else (f"validation failed; see {report.directory / 'summary.txt'}",),
        )

    def execute(  # noqa: PLR0913 -- a run's graph, its name and where it reports
        self,
        chosen: dict[str, Body],
        needs: dict[str, tuple[str, ...]],
        scope: str,
        name: str | None = None,
        out: Path | None = None,
        *,
        refresh: bool = False,
        dev: bool = False,
        stop: bool = False,
    ) -> Report:
        """Run `chosen` as a graph over `needs`, cached, show it, and return its report.

        With `stop` the run ends at its first failed step, releasing the tree and the lease at once.
        """
        name = name or time.strftime("%Y%m%d-%H%M%S")
        directory = out or self.workspace.scratch / "validate" / name
        report = Report.open(f"{scope} {name}", directory)

        def key(step: str) -> str | None:
            fingerprint = self.key(step)
            scaled = dev and step in self.CERTIFIED
            return fingerprint if fingerprint is None or not scaled else f"{fingerprint}:dev"

        cache = (Verdicts(self.workspace.scratch / "validate/cache"), key)
        tree = Tree.open(self.workspace)
        # A mutants step takes the tree itself: alone in place, shared across copies.
        chosen = {
            step: body if step == "mutants" else self.reading(tree, step, body)
            for step, body in chosen.items()
        }
        # The development loop runs the limits certifications at a tenth of their size.
        shell = self.shell.with_env({"EMBEDDED_CERTIFY": "0"}) if dev else self.shell
        with contextlib.ExitStack() as held:
            # The tree comes before the lease (`core/tree.py`): a step waiting on the tree while
            # this run holds the lease waits behind a mutants pass that waits for a reader who
            # waits for the lease. A run that scores mutants holds no hosted step.
            if "mutants" not in chosen:
                shell = held.enter_context(tree.read(shell, scope))
            # A deploy and the hosted steps that test it hold the dev lease as one, so no other
            # lane's deploy rotates the contract between them; private backends need none.
            if chosen.keys() & self.DEPLOYED and not Deployments.local(shell):
                lease = Deployments.open(shell.env).hold(shell, scope)
                shell = held.enter_context(lease)
            report.run(chosen, shell, needs, cache, refresh=refresh, stop=stop)
        self.show(report)
        self.output.result(f"report: {directory / 'report.json'}")
        return report

    def hosted(  # noqa: PLR0913 -- a run's steps, its name and where it reports
        self,
        steps: set[str],
        scope: str,
        name: str,
        out: Path,
        *,
        cloud: bool = False,
        refresh: bool = False,
        filters: tuple[str, ...] = (),
    ) -> Report:
        """Run `steps` and what they need; hosted ones against private backends unless `cloud`.

        In the cloud the deploy and the hosted lanes run under the dev lease against the shared dev
        and fixture deployments; otherwise each hosted lane gets a backend of its own, deployed
        from this tree, and nothing shared is touched. `filters` narrow every vitest step.
        """
        narrowed = (
            {step: self.lane(step, filters) for step in steps & self.FILTERED} if filters else {}
        )
        if cloud:
            chosen = {**self.closure(steps), **narrowed}
            return self.execute(chosen, self.NEEDS, scope, name, out, refresh=refresh)
        hosted = steps & {"deploy", "remote", "demo", *self.BROWSER}
        lanes = {"browser" if step in self.BROWSER else step for step in hosted - {"deploy"}}
        builds = {need for lane in lanes for need in Private.NEEDS[lane]}
        shell = self.shell.with_env({"CONVEX_EMBEDDED_HOSTED": "local"})
        validate = Validate(self.workspace, shell, self.output)
        with Private(self.workspace, shell, self.output).bodies(lanes, filters) as bodies:
            closure = validate.closure((steps - hosted) | builds)
            chosen = {**closure, **{step: narrowed[step] for step in closure if step in narrowed}}
            chosen |= bodies
            needs = {**self.NEEDS, **Private.NEEDS}
            return validate.execute(chosen, needs, scope, name, out, refresh=refresh)

    @staticmethod
    def reading(tree: Tree, step: str, body: Body) -> Body:
        def held(shell: Shell) -> Outcome | None:
            with tree.read(shell, step) as reading:
                return body(reading)

        return held

    def show(self, report: Report) -> None:
        """Show the run's table, then a block for each step that failed on its own."""
        self.output.table(report.table())
        for step in report.steps:
            if step.state != "failed":
                continue
            failures = () if step.tally is None else step.tally.failures
            lead = [
                *Report.clip(step.problems, 5),
                *(f"- {failure}" for failure in Report.clip(failures, 20)),
            ]
            log = None if step.log is None else Path(step.log)
            lines = [] if log is None else log.read_text(errors="replace").splitlines()
            self.output.failure(step.name, lines, log, lead)
        if report.cancelled:
            failed = [step.name for step in report.steps if step.state == "failed"]
            self.output.warning(
                f"stopped at the first failure ({', '.join(failed)}); "
                f"cancelled {', '.join(report.cancelled)}",
            )

    def key(self, step: str) -> str | None:
        """Fingerprint `step`'s inputs as they are now, or `None` for a step that always runs."""
        if step == "mutants":
            mutants = Mutants(self.workspace, self.shell, self.output)
            patch = Mutants.relevant(self.shell.read("jj", "diff", "--git", *mutants.lane()))
            fingerprint = Fingerprint.open(self.shell, self.workspace.root)
            rust = fingerprint.of(*self.RUST)
            typescript = fingerprint.of(Scope.PACKAGE)
            return f"{rust}:{typescript}:{hashlib.sha256(patch.encode()).hexdigest()}"
        if step not in self.INPUTS:
            return None
        fingerprint = Fingerprint.open(self.shell, self.workspace.root)
        inputs = self.INPUTS[step]
        return fingerprint.of(
            *inputs,
            masked=step not in self.ARTIFACTS,
            without=None if inputs or step in self.WHOLE else self.UNREAD,
        )

    def full(self) -> dict[str, Body]:
        workspace = self.workspace
        bodies: dict[str, Body] = {
            "install": lambda shell: Validate(workspace, shell, self.output).install(),
            "generate": lambda shell: Validate(workspace, shell, self.output).generate(),
            "contract": lambda shell: Check(workspace, shell, self.output).contract(),
            "fmt": lambda shell: Check(workspace, shell, self.output).fmt(),
            "check": lambda shell: Check(workspace, shell, self.output).vp(),
            "shape": lambda shell: Check(workspace, shell, self.output).shape(),
            "py": lambda shell: Check(workspace, shell, self.output).py(),
            "dead": lambda shell: Check(workspace, shell, self.output).dead(),
            "clippy": lambda shell: Check(workspace, shell, self.output).clippy(),
            "native": lambda shell: Validate(workspace, shell, self.output).native(),
            "wasm": lambda shell: Validate(workspace, shell, self.output).wasm(),
            "wasm-testkit": lambda shell: Validate(workspace, shell, self.output).wasm(
                testkit=True,
            ),
            "deploy": lambda shell: Validate(workspace, shell, self.output).deploy(wipe=True),
            "rust": lambda shell: Validate(workspace, shell, self.output).nextest(),
            **{lane: self.lane(lane) for lane in self.LANES},
            **{name: self.project(name) for name in self.BROWSER},
            "smoke": lambda shell: Test(workspace, shell, self.output).smoke(),
            "expo-export": lambda shell: Demo(workspace, shell, self.output).export(build=False),
        }
        return {step: bodies[step] for step in self.STEPS}

    def changed(
        self,
        lanes: tuple[str, ...] = (),
        paths: list[str] | None = None,
    ) -> dict[str, Body]:
        """Return the definition of done's steps, with `lanes` and the builds they need.

        A change to any of `paths` that Metro bundles adds the Expo export, one fallow reads the
        dead-code gate, and one under `tools/` the Python gate.
        """
        workspace = self.workspace
        bodies: dict[str, Body] = {
            **self.full(),
            "affected": lambda shell: Validate(workspace, shell, self.output).affected(),
            "mutants": lambda shell: Validate(workspace, shell, self.output).mutants(),
        }
        builds = [
            step for step in self.ARTIFACTS if any(step in self.NEEDS[lane] for lane in lanes)
        ]
        exported = ("expo-export",) if any(map(self.EXPORTED.match, paths or ())) else ()
        dead = ("dead",) if any(map(self.FALLOW.match, paths or ())) else ()
        python = ("py",) if any(path.startswith("tools/") for path in paths or ()) else ()
        steps = (
            *self.CHANGED[:-1],
            *dead,
            *python,
            *sorted(builds),
            *lanes,
            *exported,
            self.CHANGED[-1],
        )
        return {step: bodies[step] for step in steps}

    def landing(self, paths: list[str]) -> dict[str, Body]:
        """Return the steps a landing whose combined diff touches `paths` runs.

        The static gates the paths select, the Rust tests of the crates they reach and the node
        vitest lanes they can break, with only the builds those need: nothing deployed, hosted,
        in a browser or counted at certification size, which `tool main` runs against main's head.
        The landing already installed and generated.
        """
        gates = {step for path in paths for step in next(g for p, g in self.GATES if p.match(path))}
        return self.closure(gates | set(Vitest.affected(paths)), paths)

    def closure(self, steps: set[str], paths: list[str] | None = None) -> dict[str, Body]:
        """Return `steps` and every step they need, but the install and generation already done.

        `affected` runs the Rust tests of the crates `paths` reach.
        """
        wanted = set(steps)
        frontier = list(wanted)
        while frontier:
            for need in self.NEEDS.get(frontier.pop(), ()):
                if need not in wanted and need not in {"install", "generate"}:
                    wanted.add(need)
                    frontier.append(need)
        bodies = {
            **self.full(),
            "dist": lambda shell: Build(self.workspace, shell, self.output).ts(),
            "demo": lambda shell: Test(self.workspace, shell, self.output).lane("demo", wipe=False),
            "affected": lambda shell: Validate(self.workspace, shell, self.output).affected(paths),
        }
        order = (*self.STEPS, "dist", "demo", "affected")
        return {step: bodies[step] for step in order if step in wanted}

    def patch(self) -> str:
        """Return this checkout's change as `affected` and mutants see it."""
        mutants = Mutants(self.workspace, self.shell, self.output)
        return Mutants.relevant(self.shell.read("jj", "diff", "--git", *mutants.lane()))

    def mutants(self) -> None:
        """Score the change's Rust mutants and, when it touches the package, its TypeScript ones.

        Each language's record in the step's cache keeps what its run scored, what it missed, and
        the non-test sources and diff it ran against; while those are unchanged, a new test can
        only kill a missed mutant, so only those are scored again.
        """
        mutants = Mutants(self.workspace, self.shell, self.output)
        patch = mutants.change().read_text()
        rust = self.scored(
            "mutants.scoring.json",
            self.untested(patch, self.MUTATED, self.UNREAD),
            patch,
            lambda again: mutants.diff(missed=again),
        )
        scope = Scope.changed(patch)
        typescript = Typescript(self.workspace, self.shell, self.output)
        ts = (
            self.scored(
                "mutants.ts.scoring.json",
                self.untested(patch, (Scope.PACKAGE,), Scope.UNTESTED),
                patch,
                lambda again: typescript.score(scope, missed=again),
            )
            if scope.paths
            else None
        )
        mutants.settle(rust)
        typescript.settled(ts)

    def scored(
        self,
        name: str,
        source: str,
        patch: str,
        score: Callable[[tuple[str, ...] | None], Scoring | None],
    ) -> Scoring | None:
        """Score with `score`, handing it the last run's missed mutants while `source` holds."""
        record = self.workspace.scratch / "validate/cache" / name
        try:
            last = Scoring.decode(record.read_text())
        except OSError:
            last = None
        again = last.missed if last is not None and last.source == source else ()
        if again:
            self.shell.say(
                f"Only tests changed since {len(again)} mutants survived; re-scoring them.",
            )
        scoring = score(again or None)
        if scoring is not None:
            record.parent.mkdir(parents=True, exist_ok=True)
            diff = hashlib.sha256(patch.encode()).hexdigest()
            record.write_text(replace(scoring, source=source, diff=diff).encode())
        return scoring

    def untested(
        self,
        patch: str,
        mutated: tuple[str, ...],
        tests: re.Pattern[str],
    ) -> str:
        """Fingerprint the `mutated` sources but `tests`, and the part of the diff under them."""
        sources = Fingerprint.open(self.shell, self.workspace.root).of(*mutated, without=tests)
        digest = hashlib.sha256(sources.encode())
        for section in re.split(r"(?m)^(?=diff --git )", patch):
            path = section.removeprefix("diff --git a/").split(" ", 1)[0]
            ours = section.startswith("diff --git ") and path.startswith(mutated)
            if ours and not tests.match(path):
                digest.update(section.encode())
        return digest.hexdigest()

    def project(self, name: str) -> Body:
        return lambda shell: Test(self.workspace, shell, self.output).project(name)

    def covered(self, name: str, key: str) -> Body:
        """Run the Node lane `name` with coverage on, so the mutants step judges from its run.

        The mutants step maps each line to the tests that execute it by running the lanes with
        coverage on; a lane step that passes with it on is that run, so no lane runs twice.
        """

        def body(shell: Shell) -> Outcome:
            directory = Coverage.lane(self.workspace, key, name)
            covering = shell.with_env(Coverage.env(directory))
            outcome = Test(self.workspace, covering, self.output).lane(name)
            if outcome.ok:
                Coverage.record(self.workspace, key, name)
            return outcome

        return body

    def lane(self, name: str, filters: tuple[str, ...] = ()) -> Body:
        if name in self.BROWSER:
            return lambda shell: Test(self.workspace, shell, self.output).project(
                name,
                filters=filters,
                pack=False,
            )
        return lambda shell: Test(self.workspace, shell, self.output).lane(name, filters=filters)

    def generate(self) -> None:
        Generate(self.workspace, self.shell, self.output).write()

    def install(self) -> None:
        self.shell.run("pnpm", "install")

    def wasm(self, *, testkit: bool = False) -> None:
        Build(self.workspace, self.shell, self.output).wasm(testkit=testkit)

    def deploy(self, *, wipe: bool = False) -> None:
        """Deploy this tree to the dev and fixture deployments under the lease.

        With `wipe`, as the graph's deploy step asks, both are emptied first: documents an earlier
        tree wrote under another schema (a failed landing rolls the tree back, never the data)
        would fail this tree's schema validation.
        """
        deployments = Deployments.open(self.shell.env)
        with deployments.hold(self.shell, "deploy") as leased:
            if wipe:
                deployments.wipe(leased, self.workspace)
            Validate(self.workspace, leased, self.output).push()

    def push(self) -> None:
        self.shell.run(self.workspace.vp, "exec", "convex", "dev", "--once")
        self.shell.run(
            self.workspace.vp,
            "exec",
            "convex",
            "dev",
            "--once",
            cwd=self.workspace.package / "tests/fixture",
        )

    def native(self) -> None:
        shell = self.shell.with_env({"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16"})
        Build(self.workspace, shell, self.output).native("testkit")

    def affected(self, paths: list[str] | None = None) -> Outcome | None:
        selected = Rust(self.workspace, self.shell).affected(paths)
        if selected is None:
            self.shell.say("No Rust crate changed in the change.")
            return None
        return self.nextest("-E", selected)

    def nextest(self, *selection: str) -> Outcome:
        with (
            Budget.open(self.shell.env).acquire(self.shell, "nextest") as leased,
            Budget.open(leased.env).jobserver.acquire(leased) as built,
        ):
            return Validate(self.workspace, built, self.output).junit(*selection)

    def junit(self, *selection: str) -> Outcome:
        """Run nextest's `ci` profile and read its JUnit report."""
        metadata = json.loads(
            self.shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"),
        )
        junit = Path(metadata["target_directory"]) / "nextest/ci/junit.xml"
        junit.unlink(missing_ok=True)
        code = self.shell.run(
            "cargo",
            "nextest",
            "run",
            "--workspace",
            "--all-features",
            "--locked",
            "--profile",
            "ci",
            "--no-fail-fast",
            *selection,
            check=False,
            meter=Meter("nextest"),
        )
        tally = Tally.open(junit)
        if tally is None:
            return Outcome(
                problems=(f"nextest exited {code} and wrote no JUnit report at {junit}",),
            )
        return Outcome(tally, () if code == 0 else (f"nextest exited {code}",))
