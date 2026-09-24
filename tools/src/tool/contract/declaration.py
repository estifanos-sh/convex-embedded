from dataclasses import dataclass
import json
from pathlib import Path
import re
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.contract.canonical import Canonical
from tool.core.error import InvalidError

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Declaration:
    """`WIRE_DECLARATION` and `MOBILE_DECLARATION` as one JSON value.

    That is the transport surface, its bounds, and the mobile operations.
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
    OPERATION: ClassVar[re.Pattern[str]] = re.compile(r"[a-z][A-Za-z0-9.]*")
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
                and cls.bounds(data["checkpoint"], data["replay"])
                and cls.operations(data["mobile"]["operations"])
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
    def bounds(cls, checkpoint: Json, replay: Json) -> bool:
        bounds = (checkpoint["chunkBytes"], checkpoint["maxBytes"], replay["windowMs"])
        if not all(type(bound) is int and 0 < bound <= cls.MAX_SAFE_INTEGER for bound in bounds):
            return False
        # The replica bounds a checkpoint's total and its chunk count; a ceiling that is not a
        # whole number of chunks would let one bound refuse a checkpoint the other admits.
        if checkpoint["maxBytes"] % checkpoint["chunkBytes"] != 0:
            return False
        return checkpoint["owner"] == "server" and replay["owner"] == "server"

    @classmethod
    def operations(cls, operations: list[str]) -> bool:
        if not all(isinstance(path, str) and cls.OPERATION.fullmatch(path) for path in operations):
            return False
        return operations == sorted(set(operations))
