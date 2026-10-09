from typing import TYPE_CHECKING, override

from typer._types import TyperChoice

if TYPE_CHECKING:
    from enum import StrEnum

    from typer._click import Context, Parameter


class Choice(TyperChoice):
    """A choice among an enum's values that help names by one word, not by every value.

    A long list (the release steps, the mobile targets) belongs in the argument's help, grouped; the
    type column would wrap it one value a line.
    """

    def __init__(self, name: str, values: type[StrEnum]) -> None:
        super().__init__([value.value for value in values])
        self.label = name

    @override
    def get_metavar(self, param: Parameter, ctx: Context) -> str | None:
        return f"<{self.label}>"
