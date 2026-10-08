from dataclasses import dataclass
import json
from pathlib import Path
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.contract.binding import Binding
from tool.contract.canonical import Canonical
from tool.core.error import InvalidError

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Declaration:
    """`WIRE_DECLARATION`, `BINDING_DECLARATION` and `PLAN_DECLARATION` as one JSON value.

    That is the transport surface, its bounds, the storage binding's call table, and the codec of
    an edit's plan.
    """

    PATH: ClassVar[str] = "packages/embedded/src/contract/declaration.ts"
    EVALUATE: ClassVar[Path] = Path(__file__).parents[1] / "node/declaration.mts"
    ENDPOINTS: ClassVar[Mapping[str, str]] = MappingProxyType(
        {"pull": "embedded:pull", "push": "embedded:push", "upload": "embedded:upload"},
    )
    VALIDATORS = (
        "pullArgs",
        "pushArgs",
        "uploadArgs",
        "pullReturns",
        "pushReturns",
        "uploadReturns",
    )
    MAX_SAFE_INTEGER: ClassVar[int] = 2**53 - 1

    data: Json

    @classmethod
    def open(cls, workspace: Workspace, shell: Shell) -> Self:
        declaration = cls.decode(shell.read("node", cls.EVALUATE, workspace.root / cls.PATH))
        if declaration is None:
            raise InvalidError(what=str(cls.PATH), expected="a valid declaration")
        return declaration

    @classmethod
    def decode(cls, text: str) -> Self | None:
        try:
            data = json.loads(text)
            valid = (
                cls.surface(data["surface"])
                and cls.bounds(data["checkpoint"])
                and cls.requests(data["requests"])
                and Binding.decode(data["binding"]) is not None
                and cls.commands(data["plan"]) is not None
            )
        except KeyError, TypeError, AttributeError, json.JSONDecodeError:
            return None
        return cls(data) if valid else None

    @classmethod
    def surface(cls, surface: Json) -> bool:
        if any(surface["endpoints"][name] != value for name, value in cls.ENDPOINTS.items()):
            return False
        for group in ("pull", "push"):
            for variant in surface[group].values():
                fields = variant["fields"]
                if not all(isinstance(field, str) for field in fields):
                    return False
                if len(set(fields)) != len(fields):
                    return False
        if not isinstance(surface["upload"]["fields"], list) or not surface["errors"]:
            return False
        return all(
            Canonical.DIGEST.fullmatch(str(surface["validators"][name])) for name in cls.VALIDATORS
        )

    @classmethod
    def bounds(cls, checkpoint: Json) -> bool:
        bounds = (checkpoint["chunkBytes"], checkpoint["maxBytes"])
        if not all(type(bound) is int and 0 < bound <= cls.MAX_SAFE_INTEGER for bound in bounds):
            return False
        # The replica bounds a checkpoint's total and its chunk count; a ceiling that is not a
        # whole number of chunks would let one bound refuse a checkpoint the other admits.
        if checkpoint["maxBytes"] % checkpoint["chunkBytes"] != 0:
            return False
        return checkpoint["owner"] == "server"

    @classmethod
    def requests(cls, requests: Json) -> bool:
        bounds = (
            requests["pageRows"],
            requests["pageBatch"],
            requests["inboxPages"],
            requests["historyFields"],
            requests["reasonChars"],
        )
        if not all(type(bound) is int and 0 < bound <= cls.MAX_SAFE_INTEGER for bound in bounds):
            return False
        return requests["owner"] == "server"

    @staticmethod
    def commands(plan: Json) -> Binding | None:
        """Return the plan's types as a binding with no operations, its root among them."""
        binding = Binding.decode({"types": plan["types"], "operations": {}, "host": {}})
        if binding is None or plan["root"] not in {shape.name for shape in binding.shapes}:
            return None
        return binding

    @property
    def plan(self) -> Binding:
        plan = self.commands(self.data["plan"])
        if plan is None:
            raise InvalidError(what=str(self.PATH), expected="a valid plan declaration")
        return plan

    @property
    def root(self) -> str:
        return str(self.data["plan"]["root"])

    @property
    def binding(self) -> Binding:
        binding = Binding.decode(self.data["binding"])
        if binding is None:
            raise InvalidError(what=str(self.PATH), expected="a valid binding declaration")
        return binding
