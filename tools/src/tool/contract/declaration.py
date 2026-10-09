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
    # Each declared record codec: where its Rust and its TypeScript are generated.
    RECORDS: ClassVar[Mapping[str, tuple[str, str]]] = MappingProxyType(
        {
            "plan": (
                "crates/storage/src/field/commands.rs",
                "packages/embedded/src/merge/commands.ts",
            ),
            "push": ("crates/storage/src/types/push.rs", "packages/embedded/src/storage/push.ts"),
        },
    )
    # The records the artifact writes as well as reads; a plan only ever arrives from the package.
    WRITTEN: ClassVar[frozenset[str]] = frozenset({"push"})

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
                and all(cls.codec(data[name]) is not None for name in cls.RECORDS)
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
    def codec(record: Json) -> Binding | None:
        """Return a record's types as a binding with no operations, its root among them."""
        binding = Binding.decode({"types": record["types"], "operations": {}, "host": {}})
        if binding is None or record["root"] not in {shape.name for shape in binding.shapes}:
            return None
        return binding

    @property
    def records(self) -> dict[str, tuple[Binding, str]]:
        """Return each declared record's types and its root, by name."""
        records = {}
        for name in self.RECORDS:
            binding = self.codec(self.data[name])
            if binding is None:
                raise InvalidError(what=str(self.PATH), expected=f"a valid {name} declaration")
            records[name] = (binding, str(self.data[name]["root"]))
        return records

    @property
    def binding(self) -> Binding:
        binding = Binding.decode(self.data["binding"])
        if binding is None:
            raise InvalidError(what=str(self.PATH), expected="a valid binding declaration")
        return binding
