from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Self

from tool.contract.expression import Expression

if TYPE_CHECKING:
    from collections.abc import Mapping

type Fields = tuple[tuple[str, Expression], ...]


@dataclass(frozen=True, slots=True)
class Shape:
    """One declared type of the binding.

    That is a struct's `fields`, a union's `variants` under its `tag`, or an enum's `values`.
    """

    name: str
    fields: Fields = ()
    tag: str = ""
    variants: tuple[tuple[str, Fields], ...] = ()
    values: tuple[str, ...] = ()

    @classmethod
    def decode(cls, name: str, data: Mapping[str, Any]) -> Self | None:
        if "values" in data:
            values = tuple(data["values"])
            if not values or len(set(values)) != len(values):
                return None
            return cls(name, values=values)
        if "variants" in data:
            variants = []
            for variant, members in data["variants"].items():
                fields = cls.members(members)
                if fields is None:
                    return None
                variants.append((variant, fields))
            return cls(name, tag=str(data["tag"]), variants=tuple(variants)) if variants else None
        fields = cls.members(data["fields"])
        return cls(name, fields=fields) if fields else None

    @staticmethod
    def members(data: Mapping[str, str]) -> Fields | None:
        fields = []
        for field, text in data.items():
            expression = Expression.decode(text)
            if expression is None:
                return None
            fields.append((field, expression))
        return tuple(fields)

    @property
    def kind(self) -> str:
        if self.values:
            return "enum"
        return "union" if self.variants else "struct"

    @property
    def names(self) -> set[str]:
        members = [*self.fields, *(field for _, fields in self.variants for field in fields)]
        return {name for _, expression in members for name in expression.names}
