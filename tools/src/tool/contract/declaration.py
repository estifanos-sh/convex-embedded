from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import re
from types import MappingProxyType
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.contract.binding import Binding
from tool.contract.canonical import Canonical
from tool.contract.digests import Digests
from tool.core.error import InvalidError

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Declaration:
    """The contract declarations: `WIRE_`, `BINDING_`, `PLAN_`, `LIMITS_` and `DIGEST_DECLARATION`.

    That is the transport surface, its bounds, the storage binding's call table, the codec of an
    edit's plan, every bound both languages enforce, and every hash domain, as one JSON value. The
    surface's `validators` are not declared: each is the digest of what an endpoint defined from
    the package's source exports as its argument or return validator.
    """

    PATH: ClassVar[str] = "packages/embedded/src/contract/declaration.ts"
    EVALUATE: ClassVar[Path] = Path(__file__).parents[1] / "node/declaration.mts"
    ENDPOINTS: ClassVar[Mapping[str, str]] = MappingProxyType(
        {"pull": "embedded:pull", "push": "embedded:push"},
    )
    EXPORTS: ClassVar[Path] = Path(__file__).parents[1] / "node/validators.mts"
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
        data = json.loads(shell.read("node", cls.EVALUATE, workspace.root / cls.PATH))
        if isinstance(data, dict) and isinstance(data.get("surface"), dict):
            data["surface"] = cls.served(workspace, shell, data["surface"])
        declaration = cls.decode(json.dumps(data))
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
                and cls.limits(data["limits"])
                and Digests.decode(data["digest"]) is not None
                and Binding.decode(data["binding"]) is not None
                and all(cls.codec(data[name]) is not None for name in cls.RECORDS)
            )
        except KeyError, TypeError, AttributeError, json.JSONDecodeError:
            return None
        return cls(data) if valid else None

    @classmethod
    def served(cls, workspace: Workspace, shell: Shell, surface: Json) -> Json:
        """Return `surface` with each endpoint's exported validators digested in after `errors`.

        The wire identity is a literal inside the validators and is derived from these digests, so
        every identity in them is masked.
        """
        names = [str(name) for name in surface.get("endpoints", {})]
        exported = json.loads(
            shell.read("node", cls.EXPORTS, workspace.package, json.dumps(names)),
        )
        validators = {
            name: "sha256:"
            + hashlib.sha256(
                Canonical.mask(Canonical.text(json.loads(exported[name]))).encode(),
            ).hexdigest()
            for name in sorted(exported)
        }
        served: Json = {}
        for key, value in surface.items():
            if key != "validators":
                served[key] = value
            if key == "errors":
                served["validators"] = validators
        return served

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
        if not surface["errors"]:
            return False
        return all(
            Canonical.DIGEST.fullmatch(str(surface["validators"][f"{name}{part}"]))
            for name in surface["endpoints"]
            for part in ("Args", "Returns")
        )

    @classmethod
    def bounds(cls, checkpoint: Json) -> bool:
        # A checkpoint has no ceiling: a replica takes any size it declares, chunk by chunk, each
        # hash-verified. A chunk is a whole number of SHA-256 blocks, which an image's build
        # carries its digest across.
        chunk = checkpoint["chunkBytes"]
        if type(chunk) is not int or not 0 < chunk <= cls.MAX_SAFE_INTEGER or chunk % 64 != 0:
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

    @classmethod
    def limits(cls, limits: Json) -> bool:
        return bool(limits) and all(
            re.fullmatch(r"[a-z][A-Za-z]*", name)
            and type(bound) is int
            and 0 < bound <= cls.MAX_SAFE_INTEGER
            for name, bound in limits.items()
        )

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
    def digests(self) -> Digests:
        digests = Digests.decode(self.data["digest"])
        if digests is None:
            raise InvalidError(what=str(self.PATH), expected="a valid digest declaration")
        return digests

    @property
    def binding(self) -> Binding:
        binding = Binding.decode(self.data["binding"])
        if binding is None:
            raise InvalidError(what=str(self.PATH), expected="a valid binding declaration")
        return binding
