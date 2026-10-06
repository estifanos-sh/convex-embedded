import contextlib
import importlib
import inspect
from inspect import Parameter
import signal
import sys
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, NoReturn

from rich.markup import escape
import typer
from typer._click.exceptions import ClickException, NoArgsIsHelpError
import typer.main

from tool.core.page import Page
from tool.core.pages import Pages
from tool.core.screen import Screen
from tool.core.session import Session
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator, Mapping
    from types import FrameType

    from typer._click import Command as Click

    from tool.core.command import Command


class Commands:
    """The `tool` command line: Typer over each command's typed `run`.

    A command's module is imported only when it runs or a help page lists it, so `tool budget`
    never loads the build, bench or contract machinery.
    """

    SETTINGS: Mapping[str, object] = {"help_option_names": ["-h", "--help"]}
    PASSTHROUGH: Mapping[str, object] = {
        **SETTINGS,
        "allow_extra_args": True,
        "ignore_unknown_options": True,
    }

    DESCRIPTION = "Builds, tests, validates and integrates convex-embedded."
    # Each command's class as `module:Class`, in the order `tool --help` lists them.
    COMMANDS: Mapping[str, str] = MappingProxyType(
        {
            "setup": "tool.commands.setup:Setup",
            "lane": "tool.commands.lane:Lane",
            "update": "tool.commands.update:Update",
            "generate": "tool.commands.generate:Generate",
            "contract": "tool.commands.contract:Contracts",
            "build": "tool.commands.build:Build",
            "check": "tool.commands.check:Check",
            "test": "tool.commands.test:Test",
            "validate": "tool.commands.validate:Validate",
            "laws": "tool.commands.laws:Laws",
            "fuzz": "tool.commands.fuzz:Fuzz",
            "mutants": "tool.commands.mutants:Mutants",
            "bench": "tool.commands.bench:Bench",
            "size": "tool.commands.size:Size",
            "budget": "tool.commands.budget:Status",
            "stack": "tool.commands.stack:Stack",
            "land": "tool.commands.land:Land",
            "main": "tool.commands.main:Main",
            "dev": "tool.commands.dev:Dev",
            "bisect": "tool.commands.bisect:Bisect",
            "demo": "tool.commands.demo:Demo",
            "release": "tool.commands.release:Release",
        },
    )

    # The exit status of a command line the parser refused.
    USAGE = 2

    def run(self, argv: list[str], screen: Screen | None = None) -> int:
        """Parse `argv`, run the command it names on `screen`, and return its exit status.

        With no words at all on an interactive terminal it opens the TUI instead; a pipe, CI or
        `NO_COLOR` keeps the command line.
        """
        if not argv and screen is None and self.interactive(Screen()):
            from tool.tui.app import Tool  # noqa: PLC0415 -- Textual loads only for the TUI

            Tool().run()
            return 0
        split = argv.index("--") if "--" in argv else len(argv)
        words, trailing = argv[:split], tuple(argv[split + 1 :])
        chosen = [words[0]] if words and words[0] in self.COMMANDS else list(self.COMMANDS)
        app = self.app()
        session = Session(argv, screen)
        for name in chosen:
            command = self.load(name)
            self.register(app, command, session, trailing)
            if len(chosen) == 1:
                words = self.spread(words, command.greedy)
        with self.interruptible():
            return self.parse(typer.main.get_command(app), words, screen or Screen())

    @classmethod
    @contextlib.contextmanager
    def interruptible(cls) -> Iterator[None]:
        """Take a SIGTERM as an interrupt while a command runs.

        Python ends on SIGTERM without unwinding, so a private backend, a held lock's owner or a
        landing's rollback would be left as the signal found them; as an interrupt, every `finally`
        and context manager runs, as it does on Ctrl-C.
        """
        previous = signal.signal(signal.SIGTERM, cls.interrupt)
        try:
            yield
        finally:
            signal.signal(signal.SIGTERM, previous)

    @staticmethod
    def interrupt(_signal: int, _frame: FrameType | None) -> NoReturn:
        raise KeyboardInterrupt

    @staticmethod
    def interactive(screen: Screen) -> bool:
        return screen.fancy and screen.colored and Screen.terminal(sys.stdin)

    @classmethod
    def parse(cls, root: Click, words: list[str], screen: Screen) -> int:
        """Run `root` on `words`, drawing a refused command line in the theme's language."""
        try:
            done = root.main(args=words, prog_name="tool", standalone_mode=False)
        except NoArgsIsHelpError as shown:
            return shown.exit_code
        except ClickException as refused:
            context = getattr(refused, "ctx", None)
            screen.line((f"{Glyph.FAIL} ", "fail"), (refused.format_message(), "value"))
            if context is not None:
                screen.line(
                    ("  ", ""),
                    (f"{context.command_path} --help", "pink"),
                    (" lists what it takes", "dim"),
                )
            return refused.exit_code
        return done if isinstance(done, int) else 0

    def tree(self, session: Session) -> Click:
        """Return the click command of every command, as Typer builds it: what the TUI reads."""
        app = self.app()
        for name in self.COMMANDS:
            self.register(app, self.load(name), session, ())
        return typer.main.get_command(app)

    @staticmethod
    def spread(words: list[str], greedy: tuple[str, ...]) -> list[str]:
        """Repeat a greedy option before each word it takes: `--only a b` is `--only a --only b`."""
        spread: list[str] = []
        option = None
        for word in words:
            if word.startswith("-"):
                option = word if word in greedy else None
            elif option is not None and spread[-1] != option:
                spread.append(option)
            spread.append(word)
        return spread

    def app(self) -> typer.Typer:
        app = typer.Typer(
            name="tool",
            help=self.DESCRIPTION,
            rich_markup_mode="rich",
            no_args_is_help=True,
            add_completion=False,
            pretty_exceptions_enable=False,
            context_settings=dict(self.SETTINGS),
            cls=Pages,
        )
        # A callback keeps the app a group when only the invoked command is registered.
        app.callback()(self.root)
        return app

    def root(self) -> None: ...

    @classmethod
    def load(cls, name: str) -> type[Command]:
        module, _, attribute = cls.COMMANDS[name].partition(":")
        command: type[Command] = getattr(importlib.import_module(module), attribute)
        return command

    @classmethod
    def epilog(cls, command: type[Command]) -> str | None:
        if not command.examples:
            return None
        width = max(len(line) for line, _ in command.examples)
        lines = [
            f"  [pink]{escape(line.ljust(width))}[/]  [subtle]{escape(what)}[/]"
            for line, what in command.examples
        ]
        return "\n".join(["[head]Examples[/]", *lines])

    def register(
        self,
        app: typer.Typer,
        command: type[Command],
        session: Session,
        trailing: tuple[str, ...],
    ) -> None:
        settings = dict(self.PASSTHROUGH if command.passthrough else self.SETTINGS)
        if not command.verbs:
            app.command(
                command.name,
                help=escape(command.summary),
                epilog=self.epilog(command),
                rich_help_panel=command.panel,
                context_settings=settings,
                cls=Page,
            )(self.entry(command, "run", session, trailing))
            return
        verbs = typer.Typer(
            name=command.name,
            help=escape(command.summary),
            epilog=self.epilog(command),
            rich_markup_mode="rich",
            no_args_is_help=True,
            context_settings=settings,
            cls=Pages,
        )
        for verb in command.verbs:
            verbs.command(
                verb.replace("_", "-"),
                help=escape(inspect.getdoc(getattr(command, verb)) or ""),
                context_settings=settings,
                cls=Page,
            )(self.entry(command, verb, session, trailing))
        app.add_typer(verbs, rich_help_panel=command.panel)

    @staticmethod
    def entry(
        command: type[Command],
        verb: str,
        session: Session,
        trailing: tuple[str, ...],
    ) -> Callable[..., None]:
        """Return what Typer calls: `verb`'s signature without `self`, run in `session`."""
        signature = inspect.signature(getattr(command, verb), eval_str=True)
        parameters = list(signature.parameters.values())[1:]
        context = Parameter("context", Parameter.KEYWORD_ONLY, annotation=typer.Context)

        def invoke(context: typer.Context, **values: Any) -> None:  # noqa: ANN401 -- typed by the signature Typer reads
            session.run(command, verb, values, (*context.args, *trailing))

        invoke.__signature__ = signature.replace(  # ty: ignore[unresolved-attribute]
            parameters=[*parameters, context],
            return_annotation=None,
        )
        return invoke
