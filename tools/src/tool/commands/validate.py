import json
import re
import time
from typing import Annotated, ClassVar

import typer

from tool.commands.check import Check, Gate
from tool.core.command import Command
from tool.core.error import FailureError
from tool.core.fingerprint import Fingerprint
from tool.core.patch import Patch
from tool.core.verdicts import Verdicts


class Validate(Command):
    name = "validate"
    # The tracked files a gate's verdict depends on: the Rust gate keys on the Rust sources and the
    # tool, every other gate on the whole tree.
    INPUTS: ClassVar[dict[Gate, tuple[str, ...]]] = {
        Gate.RUST: ("crates/", "tools/", "Cargo.toml", "Cargo.lock", "rust-toolchain", ".config/"),
    }
    # The gates a change's touched paths select, first match wins; any other path (docs,
    # configuration) is formatting `vp check` owns.
    GATES: ClassVar[tuple[tuple[re.Pattern[str], tuple[Gate, ...]], ...]] = (
        (
            re.compile(r"tools/src/tool/(contract|node)/"),
            (Gate.CONTRACT, Gate.PY, Gate.TS, Gate.SHAPE, Gate.DEAD),
        ),
        (re.compile(r"tools/"), (Gate.PY, Gate.SHAPE, Gate.DEAD)),
        (
            re.compile(r"crates/|Cargo\.(toml|lock)$|rust-toolchain|\.config/"),
            (Gate.CONTRACT, Gate.RUST, Gate.SHAPE),
        ),
        (re.compile(r"\.ast-grep/|sgconfig\.yml$"), (Gate.SHAPE,)),
        (re.compile(r"docs/content/|packages/embedded/README\.md$"), (Gate.TS, Gate.SHAPE)),
        (
            re.compile(r"packages/embedded/src/"),
            (Gate.CONTRACT, Gate.TS, Gate.SHAPE, Gate.DEAD),
        ),
        (
            re.compile(r"packages/|demos/|package\.json$|pnpm-|tsconfig|vite\.config"),
            (Gate.TS, Gate.SHAPE, Gate.DEAD),
        ),
        (re.compile(r""), (Gate.TS,)),
    )
    summary = "Run the static gates; skip gates whose inputs passed."
    panel = "Check"
    greedy = ("--only", "--skip")
    examples = (
        ("tool validate", "every static gate"),
        ("tool validate --changed", "the gates the lane's change selects"),
        ("tool validate --only py dead", "two gates"),
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        name: Annotated[
            str | None,
            typer.Argument(metavar="NAME", help="The run's name.", show_default="a timestamp"),
        ] = None,
        *,
        changed: Annotated[
            bool,
            typer.Option("--changed", help="Only the gates the working-copy change selects."),
        ] = False,
        only: Annotated[
            list[Gate] | None,
            typer.Option(metavar="GATE...", help="Run only these gates.", show_default=False),
        ] = None,
        skip: Annotated[
            list[Gate] | None,
            typer.Option(metavar="GATE...", help="Skip these gates.", show_default=False),
        ] = None,
        no_cache: Annotated[
            bool,
            typer.Option(
                "--no-cache",
                help="Run every gate, even one whose inputs passed before; verdicts still record.",
            ),
        ] = False,
        landing: Annotated[
            str | None,
            typer.Option(
                "--landing",
                metavar="REV",
                help="A landing's gates instead: what the diff from REV selects.",
                show_default=False,
            ),
        ] = None,
        plan: Annotated[
            bool,
            typer.Option("--plan", help="Print the chosen gates (JSON); run none."),
        ] = False,
    ) -> None:
        if changed:
            selected = self.selected(Patch(self.workspace, self.shell, self.output).paths())
        elif landing is not None:
            diff = self.shell.read("jj", "diff", "--name-only", "--from", landing)
            selected = self.selected(diff.split())
        else:
            selected = list(Gate)
        chosen = [
            gate for gate in selected if (not only or gate in only) and gate not in (skip or ())
        ]
        if plan:
            # `tool land` reads this to say what it validates.
            self.output.result(json.dumps({"steps": [gate.value for gate in chosen]}))
            return
        self.validate(chosen, name or time.strftime("%Y%m%d-%H%M%S"), refresh=no_cache)

    def validate(self, chosen: list[Gate], name: str, *, refresh: bool) -> None:
        """Run `chosen` but those whose inputs passed, and write `summary.txt`, which land names."""
        directory = self.workspace.scratch / "validate" / name
        directory.mkdir(parents=True, exist_ok=True)
        verdicts = Verdicts(self.workspace.scratch / "validate/cache")
        fingerprint = Fingerprint.open(self.shell, self.workspace.root)
        prints = {inputs: fingerprint.of(*inputs) for inputs in self.INPUTS.values()}
        whole = fingerprint.of()
        keys = {gate: prints.get(self.INPUTS.get(gate, ()), whole) for gate in chosen}
        hits = [gate for gate in chosen if not refresh and verdicts.passed(gate, keys[gate])]
        errors = Check(self.workspace, self.shell, self.output).each(
            [gate for gate in chosen if gate not in hits],
        )
        lines = [f"hit  {gate}" for gate in hits]
        for gate, error in errors.items():
            if error is None:
                verdicts.record(gate, keys[gate])
            lines.append(f"ok   {gate}" if error is None else f"FAIL {gate}: {error}")
        failed = [gate for gate, error in errors.items() if error is not None]
        summary = directory / "summary.txt"
        summary.write_text("\n".join([f"{name}: {'FAILED' if failed else 'ok'}", *lines]) + "\n")
        if hits:
            self.output.result(f"unchanged since they passed: {', '.join(hits)}")
        if failed:
            raise FailureError(what=f"validation of {', '.join(failed)}", detail=f"see {summary}")

    def selected(self, paths: list[str]) -> list[Gate]:
        """Return the gates a diff touching `paths` selects, in `Gate` order."""
        wanted = {
            gate for path in paths for gate in next(g for p, g in self.GATES if p.match(path))
        }
        return [gate for gate in Gate if gate in wanted]
