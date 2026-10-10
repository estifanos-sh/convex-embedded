from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.contract.operation import Operation
from tool.contract.shape import Shape

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping

    from tool.contract.expression import Expression
    from tool.contract.shape import Fields


@dataclass(frozen=True, slots=True)
class Binding:
    """`BINDING_DECLARATION`: the types, the call table, and the host's operations.

    Declaration order is the encoding: a union's variant and an operation are numbered by their
    place, so reordering either is a contract change like any other edit.
    """

    PATH: ClassVar[re.Pattern[str]] = re.compile(r"[a-z][A-Za-z]*(\.[a-z][A-Za-z]*)?")
    TABLE: ClassVar[frozenset[str]] = frozenset({"lane", "sync", "remote"})
    HOST: ClassVar[frozenset[str]] = frozenset({"host", "post"})

    shapes: tuple[Shape, ...]
    operations: tuple[Operation, ...]
    host: tuple[Operation, ...]

    @classmethod
    def decode(cls, data: Mapping[str, Any]) -> Self | None:
        shapes = tuple(
            shape
            for name, declared in data["types"].items()
            if (shape := Shape.decode(name, declared)) is not None
        )
        operations = tuple(
            operation
            for path, declared in data["operations"].items()
            if (operation := Operation.decode(path, declared)) is not None
        )
        host = tuple(
            operation
            for path, declared in data["host"].items()
            if (operation := Operation.decode(path, declared, host=True)) is not None
        )
        counts = (len(data["types"]), len(data["operations"]), len(data["host"]))
        if counts != (len(shapes), len(operations), len(host)):
            return None
        binding = cls(shapes, operations, host)
        return binding if binding.valid else None

    @property
    def valid(self) -> bool:
        declared = {shape.name for shape in self.shapes}
        used = {
            name for item in (*self.shapes, *self.operations, *self.host) for name in item.names
        }
        paths = [operation.path for operation in (*self.operations, *self.host)]
        return (
            used <= declared
            and len(declared) == len(self.shapes)
            and len(set(paths)) == len(paths)
            and all(self.PATH.fullmatch(path) for path in paths)
            and all(operation.mode in self.TABLE for operation in self.operations)
            and all(operation.mode in self.HOST for operation in self.host)
            and all(op.returns is None for op in self.host if op.mode == "post")
            and all(self.flags(fields) for fields in self.members)
        )

    @property
    def members(self) -> list[Fields]:
        """Return every field list: each struct's, variant's and operation's."""
        fields = [shape.fields for shape in self.shapes if shape.kind == "struct"]
        fields += [members for shape in self.shapes for _, members in shape.variants]
        return fields + [operation.args for operation in (*self.operations, *self.host)]

    @staticmethod
    def flags(fields: Fields) -> bool:
        """Return whether every `flag` is a whole field, never wrapped: it is its own absence."""
        return not any(
            expression.inner is not None and "flag" in Binding.scalars(expression)
            for _, expression in fields
        )

    @staticmethod
    def scalars(expression: Expression) -> set[str]:
        if expression.inner is not None:
            return Binding.scalars(expression.inner)
        return {expression.name} if expression.kind == "scalar" else set()

    def shape(self, name: str) -> Shape:
        return next(shape for shape in self.shapes if shape.name == name)

    @property
    def recursive(self) -> set[str]:
        """Return the declared types that name themselves, directly or through others."""
        return {
            shape.name
            for shape in self.shapes
            if shape.name
            in self.reached(
                [e for _, e in shape.fields]
                + [e for _, fields in shape.variants for _, e in fields],
            )
        }

    def reached(self, roots: Iterable[Expression]) -> set[str]:
        """Return the declared types `roots` name, and every type those name in turn."""
        shapes = {shape.name: shape for shape in self.shapes}
        pending = list(roots)
        found: set[str] = set()
        while pending:
            expression = pending.pop()
            if expression.inner is not None:
                pending.append(expression.wrapped)
            elif expression.kind == "named" and expression.name not in found:
                found.add(expression.name)
                shape = shapes[expression.name]
                pending.extend(e for _, e in shape.fields)
                pending.extend(e for _, fields in shape.variants for _, e in fields)
        return found
