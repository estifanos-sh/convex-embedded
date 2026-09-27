from enum import StrEnum
from typing import TYPE_CHECKING, ClassVar, override

from tool.commands.build import Build
from tool.commands.demo import Demo
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import InvalidError, MissingError
from tool.core.outcome import Outcome
from tool.suite.bun import Bun
from tool.suite.expo import Expo
from tool.suite.hosted import Hosted
from tool.suite.rust import Rust
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace

    from tool.core.shell import Env


class Lane(StrEnum):
    UNIT = "unit"
    DEMO_UNIT = "demo-unit"
    STORAGE = "storage"
    RUNTIME = "runtime"
    SERVER = "server"
    SURFACE = "surface"
    COST = "cost"
    REMOTE = "remote"
    DEMO = "demo"
    SOAK = "soak"
    GAUNTLET = "gauntlet"
    WAL_FENCE = "wal-fence"
    BROWSER = "browser"
    BUN = "bun"
    SMOKE = "smoke"
    STRESS = "stress"
    MOBILE = "mobile"
    EXPO = "expo"
    RUST = "rust"


class Test(Command):
    name = "test"
    summary = (
        "Run a test lane: a vitest project (unit, demo-unit, storage, runtime, server, surface, "
        "cost, remote, demo, soak, gauntlet, wal-fence), or browser, bun, smoke, stress, "
        "mobile <ios|android>, expo (the Expo demo's node tests over the built addon), or rust: "
        "the workspace under nextest, --changed for only the crates the change touches and their "
        "dependents, --cost for the release-profile cost gates; every "
        "rust run must leave TMPDIR empty, and arguments after `--` go to it. With no lane, the "
        "default vitest lanes after `vp pack`."
    )
    passthrough = True
    DEFAULT = (Lane.UNIT, Lane.DEMO_UNIT, Lane.STORAGE, Lane.RUNTIME, Lane.SERVER, Lane.SURFACE)
    # Long-running suites that report failures but hold no evidence rule; every other vitest lane
    # fails unless it runs at least one test and fails and skips none.
    PLAIN = frozenset({Lane.SOAK, Lane.GAUNTLET, Lane.WAL_FENCE})
    SPECIAL = frozenset(
        {Lane.BROWSER, Lane.BUN, Lane.SMOKE, Lane.STRESS, Lane.MOBILE, Lane.EXPO, Lane.RUST},
    )
    BROWSER = ("browser", "webkit", "paged-chromium", "paged-webkit")
    # Lanes whose files are each minutes of single-threaded work take more of the budget, so they
    # run more files at once instead of setting the whole validation's length.
    SLOTS: ClassVar[dict[str, int]] = {"server": 3}
    # The browser lanes whose hosted tests skip when no deployment is on this revision's contract.
    HOSTED = frozenset({"browser", "webkit"})

    @classmethod
    @override
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("lane", nargs="?", type=Lane, choices=list(Lane))
        parser.add_argument("platform", nargs="?", choices=["ios", "android"])
        parser.add_argument(
            "--changed",
            action="store_true",
            help="rust: only the crates the change touches",
        )
        parser.add_argument("--cost", action="store_true", help="rust: the release cost gates")
        parser.add_argument(
            "--file",
            action="append",
            default=[],
            help="a vitest or browser lane: run only test files matching this filter (repeatable)",
        )
        parser.add_argument(
            "--name",
            help="a vitest or browser lane: run only tests whose name matches",
        )
        parser.add_argument(
            "--built",
            action="store_true",
            help=(
                "browser: test the dist already built (a CI job's downloaded artifact) as it is, "
                "without building the WASM or packing first"
            ),
        )
        parser.add_argument(
            "--require-deployment",
            action="store_true",
            help=(
                "fail before running when no Convex deployment URL is configured, so a missing "
                "CI secret never passes as skipped hosted tests"
            ),
        )

    @override
    def run(self, args: Namespace) -> Outcome | None:
        if args.args and args.lane is not Lane.RUST:
            received = " ".join(args.args)
            raise InvalidError(
                what="extra arguments",
                expected="for the rust lane",
                received=received,
            )
        if args.require_deployment and not self.workspace.deployment_url():
            raise MissingError(
                what="a Convex deployment URL for the hosted tests",
                fix="set VITE_CONVEX_URL (in CI, the CONVEX_DEMO_URL secret)",
            )
        what = f"test {args.lane or 'default'}"
        slots = self.SLOTS.get(str(args.lane), 1)
        with (
            Budget.open(self.shell.env).acquire(self.shell, what, slots=slots) as leased,
            Budget.open(leased.env).jobserver.acquire(leased) as built,
        ):
            test = Test(self.workspace, built, self.output)
            filters = (*args.file, *(("-t", args.name) if args.name else ()))
            match args.lane:
                case None:
                    return test.default()
                case Lane.RUST:
                    Rust(self.workspace, built).run(args.args, changed=args.changed, cost=args.cost)
                    return None
                case Lane.MOBILE:
                    if args.platform is None:
                        raise MissingError(
                            what="`tool test mobile` platform",
                            fix="name ios or android",
                        )
                    Expo(self.workspace, built).compile(args.platform)
                    return None
                case lane if lane in self.SPECIAL:
                    return test.special(lane, filters=filters, built=args.built)
                case lane:
                    return test.lane(lane, filters=filters)

    def special(
        self,
        lane: Lane,
        *,
        filters: tuple[str, ...] = (),
        built: bool = False,
    ) -> Outcome | None:
        match lane:
            case Lane.BROWSER:
                return self.browser(build=not built, filters=filters)
            case Lane.BUN:
                return Bun(self.workspace, self.shell).run()
            case Lane.SMOKE:
                return self.smoke()
            case Lane.EXPO:
                return self.expo()
            case _:
                return self.stress()

    def lane(self, name: str, *, filters: tuple[str, ...] = ()) -> Outcome:
        """Run one vitest lane and judge it by its report."""
        if name == Lane.DEMO:
            Demo(self.workspace, self.shell, self.output).build()
        extra = ("--maxWorkers=1",) if name == Lane.RUNTIME else ()
        slots = self.SLOTS.get(name, 1)
        tally = Vitest(self.workspace, self.shell).run(name, *extra, *filters, slots=slots)
        self.shell.output.tally(name, tally)
        if name in self.PLAIN:
            failed = tally is None or tally.failed > 0
            return Outcome(tally, (f"The {name} lane failed.",) if failed else ())
        return Vitest.evidenced(name, tally)

    def default(self) -> Outcome:
        self.pack()
        outcome = Outcome()
        for name in self.DEFAULT:
            outcome += self.lane(name)
        return outcome

    def browser(self, *, build: bool = True, filters: tuple[str, ...] = ()) -> Outcome:
        """Run the Chromium and WebKit lanes; unless `build` is off, build the WASM and pack first.

        Hosted tests run only against a deployment on this contract. With `filters`, each project
        runs only the files and tests they match, and a project that matches none is passed over.
        """
        if build:
            builder = Build(self.workspace, self.shell, self.output)
            builder.wasm()
            builder.wasm(testkit=True)
        outcome = Outcome()
        for name in self.BROWSER:
            outcome += self.project(name, filters=filters, pack=build)
        return outcome

    def project(self, name: str, *, filters: tuple[str, ...] = (), pack: bool = True) -> Outcome:
        """Run one browser project over the built WASM artifacts."""
        hosted = Hosted(self.workspace, self.shell)
        unhosted = hosted.unhosted()
        if unhosted is not None:
            self.shell.say(f"Hosted browser tests are skipped: {unhosted}")
        if pack:
            self.pack()
        env: Env = {} if unhosted is None else {"CONVEX_EMBEDDED_HOSTED": "off"}
        narrowed = (*filters, "--passWithNoTests") if filters else ()
        tally = Vitest(self.workspace, self.shell).run(name, *narrowed, env=env)
        self.shell.output.tally(name, tally)
        if filters and tally is not None and tally.executed == 0:
            return Outcome(tally)
        skips = bool(filters) or (unhosted is not None and name in self.HOSTED)
        outcome = Vitest.evidenced(name, tally, skips=skips)
        if skips and outcome.tally is not None:
            self.shell.say(
                f"{outcome.tally.skipped} hosted browser tests did not run: {unhosted} Set "
                f"VITE_CONVEX_URL to a deployment at contract {hosted.contract} to run them.",
            )
        return outcome

    def smoke(self) -> None:
        with Dist.open(self.workspace).read(self.shell, "smoke") as reading:
            reading.run("node", "tests/node/smoke.ts", cwd=self.workspace.package)

    def expo(self) -> None:
        """Run the Expo demo's node tests against the package's build and this host's addon."""
        build = Build(self.workspace, self.shell, self.output)
        build.ts()
        build.native()
        demo = self.workspace.root / Demo.EXPO
        tests = sorted(path.relative_to(demo) for path in (demo / "tests").glob("*.ts"))
        with Dist.open(self.workspace).read(self.shell, "expo tests") as reading:
            reading.run(self.workspace.vp, "exec", "tsx", "--test", *tests, cwd=demo)

    def stress(self) -> None:
        with Dist.open(self.workspace).read(self.shell, "stress") as reading:
            reading.run("node", "tests/node/stress.ts", cwd=self.workspace.package)

    def pack(self) -> None:
        with Dist.open(self.workspace).write(self.shell, "vp pack") as writing:
            writing.run(self.workspace.vp, "pack", cwd=self.workspace.package)
