from dataclasses import dataclass
import hashlib
import hmac
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, ClassVar, Self

import xxhash

from tool.core.error import MismatchError

if TYPE_CHECKING:
    from collections.abc import Mapping

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Digests:
    """The hash domains `DIGEST_DECLARATION` registers, and the fixture each one must reproduce.

    Each domain's fixture is its digest over fixed parts, derived here from the declaration alone
    (Python's `hashlib`, `hmac` and `xxhash`), so Rust's `Hasher` and TypeScript's are each held to
    a third implementation rather than to one another.
    """

    HASHES: ClassVar[frozenset[str]] = frozenset({"sha256", "content", "hmac", "xxh3"})
    PATH: ClassVar[re.Pattern[str]] = re.compile(r"[a-z][a-z0-9-]*(/[a-z][a-z0-9-]*)*")
    NAME: ClassVar[re.Pattern[str]] = re.compile(r"[a-z][A-Za-z0-9]*")
    # The parts every fixture hashes: an empty variable part, a variable part, a fixed part.
    EMPTY: ClassVar[bytes] = b""
    TEXT: ClassVar[bytes] = b"convex-embedded"
    FIXED: ClassVar[bytes] = bytes(range(32))
    SECRET: ClassVar[bytes] = bytes(range(32, 64))
    EXAMPLE: ClassVar[tuple[str, ...]] = (
        "run",
        "-q",
        "--locked",
        "-p",
        "value",
        "--example",
        "digests",
    )
    SCRIPT: ClassVar[Path] = Path(__file__).parents[1] / "node/digests.mts"

    domains: Mapping[str, Mapping[str, str]]

    @classmethod
    def decode(cls, declared: object) -> Self | None:
        if not isinstance(declared, dict) or not declared:
            return None
        paths: set[str] = set()
        for name, entry in declared.items():
            if not (
                isinstance(name, str)
                and cls.NAME.fullmatch(name)
                and isinstance(entry, dict)
                and set(entry) == {"path", "hash", "about"}
                and isinstance(entry["path"], str)
                and cls.PATH.fullmatch(entry["path"])
                and entry["path"] not in paths
                and entry["hash"] in cls.HASHES
                and isinstance(entry["about"], str)
            ):
                return None
            paths.add(entry["path"])
        return cls(declared)

    @staticmethod
    def constant(name: str) -> str:
        return re.sub("([A-Z])", "_\\g<1>", name).upper()

    def spelling(self, name: str) -> bytes:
        entry = self.domains[name]
        if entry["hash"] == "content":
            return b""
        return f"convex-embedded/{entry['path']}\0".encode()

    def seed(self, name: str) -> int:
        return int.from_bytes(hashlib.sha256(self.spelling(name)).digest()[:8], "big")

    def fixture(self, name: str) -> str:
        """Return the digest of `name` over the fixed parts, as lowercase hex."""
        if self.domains[name]["hash"] == "xxh3":
            return xxhash.xxh3_64_hexdigest(self.FIXED, seed=self.seed(name))
        message = (
            self.spelling(name)
            + len(self.EMPTY).to_bytes(4, "big")
            + self.EMPTY
            + len(self.TEXT).to_bytes(4, "big")
            + self.TEXT
            + self.FIXED
        )
        if self.domains[name]["hash"] == "hmac":
            return hmac.new(self.SECRET, message, hashlib.sha256).hexdigest()
        return hashlib.sha256(message).hexdigest()

    @property
    def fixtures(self) -> str:
        """Every domain's fixture, a line each: its constant name and its hex digest."""
        return "".join(f"{self.constant(name)} {self.fixture(name)}\n" for name in self.domains)

    def named(self, hashes: tuple[str, ...]) -> list[str]:
        return [name for name, entry in self.domains.items() if entry["hash"] in hashes]

    def rust(self, header: str) -> str:
        blocks = [
            self.block(kind, self.named(hashes), self.RUST)
            for kind, hashes in (
                ("Domain", ("sha256", "content")),
                ("Keyed", ("hmac",)),
                ("Local", ("xxh3",)),
            )
        ]
        return (
            f"{header}//! Every registered hash domain, declared once"
            " (`packages/embedded/src/contract/digest.ts`).\n\n"
            "use crate::digest::{Domain, Keyed, Local};\n\n" + "\n".join(blocks)
        )

    def typescript(self, header: str) -> str:
        """`Domain` and `Keyed`: the TypeScript side computes no device-only `xxh3` domain."""
        blocks = [
            self.block(kind, self.named(hashes), self.TYPESCRIPT)
            for kind, hashes in (("Domain", ("sha256", "content")), ("Keyed", ("hmac",)))
        ]
        return (
            f"{header}/** Every registered hash domain, declared once"
            " (`src/contract/digest.ts`). */\n" + "\n".join(blocks)
        )

    RUST: ClassVar[tuple[str, str, str, str]] = (
        "impl {kind} {{\n",
        "    /// {about}\n    pub const {name}: Self = Self::new({literal});\n",
        '        ("{name}", Self::{name}),\n',
        (
            "\n    /// Every registered domain of this kind, by name: what the fixtures\n"
            "    /// enumerate.\n"
            "    pub const ALL: &[(&str, Self)] = &[\n{listed}    ];\n}}\n"
        ),
    )
    TYPESCRIPT: ClassVar[tuple[str, str, str, str]] = (
        (
            "export class {kind} {{\n"
            "  readonly #bytes: Uint8Array;\n\n"
            "  private constructor(spelling: string) {{\n"
            "    this.#bytes = new TextEncoder().encode(\n"
            '      spelling === "" ? "" : `${{spelling}}\\0`,\n'
            "    );\n"
            "  }}\n\n"
            "  /** What a hash under this domain writes first. */\n"
            "  get bytes(): Uint8Array {{\n"
            "    return this.#bytes;\n"
            "  }}\n\n"
        ),
        "  /** {about} */\n  static readonly {name} = new {kind}({spelling});\n",
        '    ["{name}", {kind}.{name}],\n',
        (
            "\n  /** Every registered domain of this kind, by name: what the fixtures enumerate.\n"
            "   */\n"
            "  static readonly ALL: readonly (readonly [string, {kind}])[] = [\n{listed}  ];\n}}\n"
        ),
    )

    def block(self, kind: str, names: list[str], templates: tuple[str, str, str, str]) -> str:
        """One kind's class or `impl`: each domain's constant, then `ALL` listing them."""
        opening, constant, entry, closing = templates
        constants = "".join(
            constant.format(
                kind=kind,
                about=self.domains[name]["about"],
                name=self.constant(name),
                literal=self.literal(name, kind),
                spelling=json.dumps(self.spelling(name).decode().rstrip("\0")),
            )
            for name in names
        )
        listed = "".join(entry.format(kind=kind, name=self.constant(name)) for name in names)
        return opening.format(kind=kind) + constants + closing.format(kind=kind, listed=listed)

    def literal(self, name: str, kind: str) -> str:
        if kind == "Local":
            digits = f"{self.seed(name):016x}"
            return "0x" + "_".join(digits[at : at + 4] for at in range(0, 16, 4))
        return 'b"' + self.spelling(name).decode().replace("\0", "\\0") + '"'

    def verify(self, workspace: Workspace, shell: Shell) -> None:
        """Fail unless Rust's `Hasher` and TypeScript's each reproduce every fixture."""
        expected = self.fixtures
        rust = shell.read("cargo", *self.EXAMPLE, cwd=workspace.root)
        typescript = shell.read("node", self.SCRIPT, workspace.package)
        local = {
            self.constant(name) for name, entry in self.domains.items() if entry["hash"] == "xxh3"
        }
        # TypeScript computes no `xxh3` domain, so its lines are every other one's.
        shared = "".join(
            line
            for line in expected.splitlines(keepends=True)
            if line.split(" ", 1)[0] not in local
        )
        for side, found, want in (("Rust", rust, expected), ("TypeScript", typescript, shared)):
            if sorted(found.splitlines()) != sorted(want.splitlines()):
                wrong = sorted(set(found.splitlines()) ^ set(want.splitlines()))
                raise MismatchError(
                    what=f"{side}'s digest fixtures",
                    expected="every domain's fixture as `tool contract` derives it",
                    found=f"{len(wrong)} differing lines, first {wrong[0] if wrong else ''}",
                )
