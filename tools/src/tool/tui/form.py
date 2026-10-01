from pathlib import Path
import shlex
from typing import TYPE_CHECKING, ClassVar

from typer._click.types import IntParamType

from tool.tui.field import Field

if TYPE_CHECKING:
    from collections.abc import Mapping

    from typer._click import Command as Click
    from typer._click import Parameter

    from tool.tui.field import Kind, Value


class Form:
    """A command's parameters as fields, and the command line their values spell.

    It reads the click command Typer builds from the `Command.line` signature, the same object the
    parser checks a command line against, so there is no second list of options to keep.
    """

    # The field that takes the words a passthrough command hands on after `--`.
    EXTRA: ClassVar[str] = "extra"

    def __init__(self, path: tuple[str, ...], command: Click, *, passthrough: bool) -> None:
        self.path = path
        self.command = command
        self.passthrough = passthrough
        fields = [
            self.field(param)
            for param in command.params
            if param.name not in {"help", "context"} and param.expose_value
        ]
        if passthrough:
            fields.append(
                Field(
                    name=self.EXTRA,
                    title="Passed on",
                    help="Words handed to the tool this command wraps, after `--`.",
                    kind="words",
                ),
            )
        self.fields = tuple(fields)

    @staticmethod
    def field(param: Parameter) -> Field:
        name = param.name or ""
        flag = bool(getattr(param, "is_flag", False))
        choices = tuple(str(choice) for choice in getattr(param.type, "choices", ()))
        many = bool(param.multiple) or param.nargs == -1
        arity = param.nargs if param.nargs > 1 else 0
        kind: Kind
        if flag:
            kind = "toggle"
        elif choices:
            kind = "choices" if many else "select"
        else:
            kind = "words" if many or arity else "text"
        default = None if callable(param.default) else param.default
        shown = getattr(param, "show_default", None)
        if kind == "toggle":
            value: Value = bool(default)
        elif kind in {"choices", "words"}:
            value = tuple(str(getattr(item, "value", item)) for item in default or ())
        else:
            value = None if default is None else str(getattr(default, "value", default))
        return Field(
            name=name,
            title=name.replace("_", " ").capitalize(),
            help=getattr(param, "help", None) or "",
            kind=kind,
            flags=tuple(param.opts) if param.param_type_name == "option" else (),
            off=tuple(param.secondary_opts),
            choices=choices,
            default=value,
            required=param.required,
            arity=arity,
            integer=isinstance(param.type, IntParamType),
            low=getattr(param.type, "min", None),
            exists=bool(getattr(param.type, "exists", False)),
            file=getattr(param.type, "dir_okay", True) is False,
            hint=shown if isinstance(shown, str) else Form.hint(default),
            metavar=(param.metavar or name).lower(),
        )

    @staticmethod
    def hint(default: object) -> str:
        if default is None or isinstance(default, bool):
            return ""
        if isinstance(default, (list, tuple)):
            return " ".join(str(getattr(item, "value", item)) for item in default)
        return str(getattr(default, "value", default))

    @property
    def defaults(self) -> dict[str, Value]:
        return {field.name: field.default for field in self.fields}

    def words(self, field: Field, value: Value) -> list[str]:
        """Return the words `value` spells for `field`: none when it is the field's default."""
        if value == field.default or value in {None, ""}:
            return []
        if field.kind == "toggle":
            return list(field.flags[:1] if value else field.off[:1])
        items = list(value) if isinstance(value, tuple) else [str(value)]
        if field.positional or field.name == self.EXTRA:
            return items
        # A fixed-size value follows its flag whole; a repeatable option repeats its flag.
        if field.arity or not isinstance(value, tuple):
            return [field.flags[0], *items]
        return [word for item in items for word in (field.flags[0], item)]

    def problems(self, values: Mapping[str, Value]) -> list[str]:
        """Say what keeps `values` from spelling a command line the parser would take as meant."""
        found = []
        missing = False
        for field in self.fields:
            value = values.get(field.name, field.default)
            unset = value in {None, "", ()} or value is False
            if field.positional and field.name != self.EXTRA:
                if missing and not unset:
                    found.append(f"{field.title} needs the arguments before it")
                missing = missing or unset
            found.extend(self.faults(field, value))
        return found

    def faults(self, field: Field, value: Value) -> list[str]:
        """Say what is wrong with `value` for `field` alone; an empty field takes its default."""
        found = []
        unset = value in {None, "", ()} or value is False
        if field.required and unset:
            found.append(f"{field.title} is required")
        items = value if isinstance(value, tuple) else (value,) if isinstance(value, str) else ()
        if field.name != self.EXTRA and any(item.startswith("-") for item in items):
            found.append(f"{field.title} cannot start with -")
        if field.arity and items and len(items) != field.arity:
            found.append(f"{field.title} takes {field.arity} words")
        if field.integer:
            found.extend(self.numbers(field, items))
        if field.exists:
            found.extend(
                f"{field.title}: {item} does not exist"
                for item in items
                if item and not Path(item).exists()
            )
        if field.file:
            found.extend(
                f"{field.title}: {item} is a directory" for item in items if Path(item).is_dir()
            )
        return found

    @staticmethod
    def numbers(field: Field, items: tuple[str, ...]) -> list[str]:
        """Say which of `items` is not a whole number an integer field takes."""
        for item in items:
            if not item.isdigit():
                return [f"{field.title} is a whole number"]
            if field.low is not None and int(item) < field.low:
                return [f"{field.title} is at least {field.low}"]
        return []

    def argv(self, values: Mapping[str, Value]) -> list[str]:
        """Return the command line `values` spell: arguments, then options, then `--`.

        Arguments come first because a greedy option (`--only a b`) takes every word after it.
        """
        options: list[str] = []
        arguments: list[str] = []
        extra: list[str] = []
        # A positional at its default is left out only when none after it is spelled, or the
        # later one would take its place.
        later = False
        for field in reversed(self.fields):
            value = values.get(field.name, field.default)
            words = self.words(field, value)
            if field.name == self.EXTRA:
                extra = words
            elif field.positional:
                if not words and later and field.default not in {None, ""}:
                    words = [str(field.default)]
                later = later or bool(words)
                arguments[:0] = words
            else:
                options[:0] = words
        return [*self.path, *arguments, *options, *(["--", *extra] if extra else [])]

    def line(self, values: Mapping[str, Value]) -> str:
        return shlex.join(["tool", *self.argv(values)])
