from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.contract.expression import Expression
from tool.contract.shape import Shape

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.contract.shape import Fields


@dataclass(frozen=True, slots=True)
class Operation:
    """One operation of the call table.

    That is its receiver path, how it is answered, its positional arguments, and what it returns
    (`None` for nothing).
    """

    MODES: ClassVar[frozenset[str]] = frozenset({"lane", "sync", "behind", "remote", "host"})

    path: str
    mode: str
    args: Fields
    returns: Expression | None

    @classmethod
    def decode(cls, path: str, data: Mapping[str, Any], *, host: bool = False) -> Self | None:
        mode = str(data.get("mode", "host" if host else "lane"))
        args = Shape.members(data.get("args", {}))
        returns = data.get("returns")
        result = None if returns is None else Expression.decode(str(returns))
        if mode not in cls.MODES or args is None or (returns is not None and result is None):
            return None
        return cls(path, mode, args, result)

    @property
    def names(self) -> set[str]:
        expressions = [expression for _, expression in self.args]
        if self.returns is not None:
            expressions.append(self.returns)
        return {name for expression in expressions for name in expression.names}
