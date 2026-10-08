from enum import StrEnum
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.build import Build
from tool.commands.demo import Demo
from tool.core.budget import Budget
from tool.core.choice import Choice
from tool.core.command import Command
from tool.core.deployments import Deployments
from tool.core.dist import Dist
from tool.core.error import InvalidError, MissingError
from tool.core.outcome import Outcome
from tool.core.tally import Tally
from tool.suite.bun import Bun
from tool.suite.expo import Expo
from tool.suite.hosted import Hosted
from tool.suite.rust import Rust
from tool.suite.soak import Soak
from tool.suite.vitest import Vitest

if TYPE_CHECKING:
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


class Platform(StrEnum):
    IOS = "ios"
    ANDROID = "android"


class Test(Command):
    name = "test"
    summary = "Run a test lane; pass only if it runs tests and fails none."
    panel = "Check and test"
    passthrough = True
    examples = (
        ("tool test", "the six default vitest lanes"),
        ("tool test unit --file contract", "files matching `contract`"),
        ("tool test server --name inbox", "tests named like `inbox`"),
        ("tool test rust --changed", "the crates the change reaches"),
        ("tool test rust -- -p merge", "`--` hands the rest to nextest"),
        ("tool test mobile ios", "compile the Expo app for iOS"),
        ("tool test browser --built", "test the dist a CI job downloaded"),
        ("tool test remote --soak 7 --latency 60", "the model machine's long pass"),
    )
    DEFAULT = (Lane.UNIT, Lane.DEMO_UNIT, Lane.STORAGE, Lane.RUNTIME, Lane.SERVER, Lane.SURFACE)
    # Long-running suites that report failures but hold no evidence rule; every other vitest lane
    # fails unless it runs at least one test and fails and skips none.
    PLAIN = frozenset({Lane.SOAK, Lane.GAUNTLET, Lane.WAL_FENCE})
    SPECIAL = frozenset(
        {Lane.BROWSER, Lane.BUN, Lane.SMOKE, Lane.STRESS, Lane.MOBILE, Lane.EXPO, Lane.RUST},
    )
    BROWSER = ("browser", "webkit")
    # Lanes whose files are each minutes of single-threaded work take more of the budget, so they
    # run more files at once instead of setting the whole validation's length.
    SLOTS: ClassVar[dict[str, int]] = {"server": 3}
    # The browser lanes whose hosted tests skip when no deployment is on this revision's contract.
    HOSTED = frozenset({"browser", "webkit"})
    # The vitest lanes that run against the shared dev or fixture deployment.
    DEPLOYED = frozenset({"remote", "demo", "gauntlet"})
    # The vitest lanes that load the Node addon. `dist/native` holds whatever the last native build
    # left there, a bench's or a package's shipped profile without the testkit hooks or one behind
    # the binding contract, so each of these builds its own first (`validate` builds it once, as
    # its `native` step, and calls the lanes directly).
    ADDON = frozenset(
        {Lane.UNIT, Lane.STORAGE, Lane.RUNTIME, Lane.SURFACE, Lane.REMOTE, Lane.WAL_FENCE},
    )
    LANES = (
        "A vitest project (unit, demo-unit, storage, runtime, server, surface, cost, remote, demo, "
        "soak, gauntlet, wal-fence), or browser, bun, smoke, stress, mobile, expo (the Expo "
        "demo's node tests), rust. None runs "
        "unit, demo-unit, storage, runtime, server and surface after `vp pack`."
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        lane: Annotated[
            Lane | None,
            typer.Argument(
                metavar="LANE",
                click_type=Choice("lane", Lane),
                help=LANES,
                show_default=False,
            ),
        ] = None,
        platform: Annotated[
            Platform | None,
            typer.Argument(metavar="PLATFORM", help="mobile: ios or android.", show_default=False),
        ] = None,
        *,
        file: Annotated[
            list[str] | None,
            typer.Option(
                help="Run only test files matching this filter; repeatable.",
                rich_help_panel="Narrow a vitest or browser lane",
                show_default=False,
            ),
        ] = None,
        name: Annotated[
            str | None,
            typer.Option(
                help="Run only tests whose name matches.",
                rich_help_panel="Narrow a vitest or browser lane",
                show_default=False,
            ),
        ] = None,
        changed: Annotated[
            bool,
            typer.Option(
                "--changed",
                help="Only the crates the change touches, and their dependents.",
                rich_help_panel="Rust lane",
            ),
        ] = False,
        cost: Annotated[
            bool,
            typer.Option(
                "--cost",
                help="The release-profile cost gates.",
                rich_help_panel="Rust lane",
            ),
        ] = False,
        built: Annotated[
            bool,
            typer.Option(
                "--built",
                help="Test the dist already built (a CI job's artifact); build and pack nothing.",
                rich_help_panel="Browser and Node lanes",
            ),
        ] = False,
        soak: Annotated[
            int | None,
            typer.Option(
                metavar="SEED",
                help=(
                    "Run the remote model machine's long pass (tests/remote/model.ts) at this "
                    "Hegel seed, and show the steps it drew per kind."
                ),
                rich_help_panel="Remote model soak",
                show_default=False,
            ),
        ] = None,
        cases: Annotated[
            int,
            typer.Option(help="Cases the soak draws.", rich_help_panel="Remote model soak"),
        ] = 15,
        steps: Annotated[
            int,
            typer.Option(help="Most steps a soak case draws.", rich_help_panel="Remote model soak"),
        ] = 40,
        latency: Annotated[
            int | None,
            typer.Option(
                help="Milliseconds on every device's link, instead of drawn.",
                rich_help_panel="Remote model soak",
                show_default=False,
            ),
        ] = None,
        devices: Annotated[
            int | None,
            typer.Option(
                help="Devices in every case, instead of drawn.",
                rich_help_panel="Remote model soak",
                show_default=False,
            ),
        ] = None,
        pages: Annotated[
            int | None,
            typer.Option(
                help="How many times `page` and `more` weigh against every other step.",
                rich_help_panel="Remote model soak",
                show_default=False,
            ),
        ] = None,
        require_deployment: Annotated[
            bool,
            typer.Option(
                "--require-deployment",
                help=(
                    "Fail before running when no Convex deployment URL is configured, so a "
                    "missing CI secret never passes as skipped hosted tests."
                ),
            ),
        ] = False,
    ) -> Outcome | None:
        if self.extra and lane is not Lane.RUST:
            raise InvalidError(
                what="extra arguments",
                expected="for the rust lane (after `--`)",
                received=" ".join(self.extra),
            )
        if require_deployment and not self.workspace.deployment_url():
            raise MissingError(
                what="a Convex deployment URL for the hosted tests",
                fix="set VITE_CONVEX_URL (in CI, the CONVEX_DEMO_URL secret)",
            )
        if lane is Lane.MOBILE and platform is None:
            raise MissingError(
                what="`tool test mobile` platform",
                fix="name one: `tool test mobile ios` or `tool test mobile android`",
            )
        filters = (*(file or ()), *(("-t", name) if name else ()))
        if not built and (lane is None or lane in self.ADDON):
            # The build takes its own `dist` lock and jobserver tokens, never a slot.
            self.addon()
        match lane:
            case None:
                return self.default()
            case Lane.RUST | Lane.MOBILE:
                return self.compiled(lane, platform, changed=changed, cost=cost)
            case lane if lane in self.SPECIAL:
                return self.special(lane, filters=filters, built=built)
            case Lane.DEMO:
                # The demo bundle serves the package's WASM artifact, which `dist` alone lacks.
                Build(self.workspace, self.shell, self.output).wasm()
                return self.lane(lane, filters=filters)
            case lane:
                drawn = None if soak is None else Soak(soak, cases, steps, latency, devices, pages)
                return self.lane(lane, filters=filters, soak=drawn)

    def compiled(
        self,
        lane: Lane,
        platform: Platform | None,
        *,
        changed: bool,
        cost: bool,
    ) -> Outcome | None:
        """Run the rust lane, or compile the Expo app, holding a slot and a jobserver token."""
        with (
            Budget.open(self.shell.env).acquire(self.shell, f"test {lane}") as leased,
            Budget.open(leased.env).jobserver.acquire(leased) as building,
        ):
            if lane is Lane.RUST:
                test = Test(self.workspace, building, self.output)
                return test.rust(changed=changed, cost=cost, extra=list(self.extra))
            if platform is not None:
                Expo(self.workspace, building).compile(platform)
            return None

    def addon(self) -> None:
        Build(self.workspace, self.shell, self.output).native("testkit")

    def rust(self, *, changed: bool, cost: bool, extra: list[str]) -> Outcome | None:
        tally = Rust(self.workspace, self.shell).run(extra, changed=changed, cost=cost)
        if tally is None:
            return None
        self.output.tally("rust", tally)
        failed = tally.failed or tally.errors
        return Outcome(
            tally,
            (f"nextest reported {tally.failed} failing tests.",) if failed else (),
        )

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

    def lane(
        self,
        name: str,
        *,
        filters: tuple[str, ...] = (),
        wipe: bool = True,
        soak: Soak | None = None,
    ) -> Outcome:
        """Run one vitest lane and judge it by its report; a hosted one under the dev lease."""
        if soak is not None:
            return self.soaked(name, filters, soak)
        if name in self.DEPLOYED:
            with Deployments.open(self.shell.env).hold(self.shell, f"test {name}") as leased:
                test = Test(self.workspace, leased, self.output)
                return test.vitest(name, filters=filters, wipe=wipe)
        return self.vitest(name, filters=filters, wipe=wipe)

    def soaked(self, name: str, filters: tuple[str, ...], soak: Soak) -> Outcome:
        """Run the remote model machine's long pass and show the steps it drew per kind."""
        if name != Lane.REMOTE:
            raise InvalidError(what="--soak", expected="with the remote lane", received=name)
        tally = self.workspace.scratch / "soak" / f"model-{soak.seed}.json"
        tally.parent.mkdir(exist_ok=True)
        tally.unlink(missing_ok=True)
        shell = self.shell.with_env(soak.env(tally))
        outcome = Test(self.workspace, shell, self.output).lane(name, filters=filters or ("model",))
        drawn = Soak.drawn(tally)
        if drawn is not None:
            self.output.table(drawn)
        return outcome

    def vitest(self, name: str, *, filters: tuple[str, ...] = (), wipe: bool = True) -> Outcome:
        if name == Lane.DEMO:
            return self.demo(filters, wipe=wipe)
        extra = ("--maxWorkers=1",) if name == Lane.RUNTIME else ()
        slots = self.SLOTS.get(name, 1)
        vitest = Vitest(self.workspace, self.shell)
        tally = vitest.run(name, *extra, *filters, slots=slots)
        self.shell.output.tally(name, tally)
        if name in self.PLAIN:
            failed = tally is None or tally.failed > 0
            return Outcome(tally, (f"The {name} lane failed.",) if failed else ())
        return Vitest.evidenced(name, tally, skips=bool(filters), ended=vitest.exit)

    def demo(self, filters: tuple[str, ...], *, wipe: bool = True) -> Outcome:
        """Bundle the demo over a `dist` no build swaps under it, wipe dev, and run the lane.

        Documents earlier runs left on the dev deployment skew the demo's durability counts, so
        each run starts from an empty deployment; the caller holds the dev lease. A run against a
        private local backend holds no lease and wipes nothing: the backend is its own. A validate
        graph passes `wipe=False`: its deploy step, which this step waits on, wiped already, and the
        hosted browser steps running beside this one read rows a wipe here would delete.
        """
        Demo(self.workspace, self.shell, self.output).package()
        with Dist.open(self.workspace).read(self.shell, "demo") as reading:
            Demo(self.workspace, reading, self.output).bundle()
            if wipe and not Deployments.local(reading):
                Deployments.open(reading.env).wipe(reading, self.workspace, fixture=False)
            tally = Vitest(self.workspace, reading).run(Lane.DEMO, *filters)
        self.shell.output.tally(Lane.DEMO, tally)
        return Vitest.evidenced(Lane.DEMO, tally, skips=bool(filters))

    def default(self) -> Outcome:
        self.pack()
        outcome = Outcome()
        tallies: list[tuple[str, Tally | None]] = []
        for name in self.DEFAULT:
            lane = self.lane(name)
            tallies.append((name, lane.tally))
            outcome += lane
        self.output.table(Tally.table(tallies))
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
        """Run one browser project over the built WASM artifacts; a hosted one under the lease."""
        if name in self.HOSTED and self.workspace.deployment_url():
            what = f"test {name}"
            with Deployments.open(self.shell.env).hold(self.shell, what) as leased:
                return Test(self.workspace, leased, self.output).browse(name, filters, pack=pack)
        return self.browse(name, filters, pack=pack)

    def browse(self, name: str, filters: tuple[str, ...], *, pack: bool) -> Outcome:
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
        with (
            Dist.open(self.workspace).read(self.shell, "smoke") as held,
            Budget.open(held.env).acquire(held, "smoke") as reading,
        ):
            reading.run("node", "tests/node/smoke.ts", cwd=self.workspace.package)

    def expo(self) -> None:
        """Run the Expo demo's node tests against the package's build and this host's addon."""
        build = Build(self.workspace, self.shell, self.output)
        build.ts()
        build.native()
        demo = self.workspace.root / Demo.EXPO
        tests = sorted(path.relative_to(demo) for path in (demo / "tests").glob("*.ts"))
        with (
            Dist.open(self.workspace).read(self.shell, "expo tests") as held,
            Budget.open(held.env).acquire(held, "expo tests") as reading,
        ):
            reading.run(self.workspace.vp, "exec", "tsx", "--test", *tests, cwd=demo)

    def stress(self) -> None:
        with (
            Dist.open(self.workspace).read(self.shell, "stress") as held,
            Budget.open(held.env).acquire(held, "stress") as reading,
        ):
            reading.run("node", "tests/node/stress.ts", cwd=self.workspace.package)

    def pack(self) -> None:
        with Dist.open(self.workspace).write(self.shell, "vp pack") as writing:
            writing.run(self.workspace.vp, "pack", cwd=self.workspace.package)
