from dataclasses import dataclass
import re
from types import MappingProxyType
from typing import ClassVar


@dataclass(frozen=True, slots=True)
class Symbol:
    """One item of a WASM module, named as twiggy demangles it, and the crate its code belongs to.

    A function belongs to the crate of its path, or for `<Type as Trait>::f` to the crate of
    `Type` unless that is a standard or primitive type, when it belongs to the trait's crate. A
    standard-library function monomorphized for another crate's type (`drop_in_place<storage::X>`,
    `Vec<merge::Y>::push`) also names that crate as `serves`.
    """

    name: str
    size: int

    STANDARD: ClassVar[frozenset[str]] = frozenset(
        {"core", "alloc", "std", "compiler_builtins", "panic_abort", "std_detect", "wasi"},
    )
    # The crates a family groups, by prefix; every other crate is its own family.
    FAMILIES: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {
            "convex": "convex",
            "napi": "napi",
            "serde": "serde",
            "getrandom": "getrandom",
            "rand": "rand",
            "futures": "futures",
            "tokio": "tokio",
            "icu_": "icu",
        },
    )
    METADATA: ClassVar[tuple[str, ...]] = (
        "custom section",
        "type[",
        "import ",
        "export ",
        "elem[",
        "table[",
        "memory[",
        "global[",
        "start",
        "code section",
        "wasm magic bytes",
    )
    HASH: ClassVar[re.Pattern[str]] = re.compile(r"\[[0-9a-f]{6,16}\]")
    SEGMENT: ClassVar[re.Pattern[str]] = re.compile(r"(?<![\w:])([a-z_][a-z0-9_]*)::")
    PREFIX: ClassVar[re.Pattern[str]] = re.compile(
        r"^(?:&(?:mut )?|\*(?:const|mut) |dyn |\[|\(|_ )+",
    )

    @property
    def plain(self) -> str:
        """Return the name without the crate disambiguators v0 demangling prints."""
        return self.HASH.sub("", self.name)

    @property
    def kind(self) -> str:
        """Return what the item is: a function, a data segment, or a section of the module."""
        if self.name.startswith(("data segment", "data[")):
            return "data"
        if self.name.endswith("subsection"):
            return "names"
        if self.name.startswith(self.METADATA) or self.name.endswith("section headers"):
            return "metadata"
        return "function"

    @property
    def crate(self) -> str:
        if self.kind != "function":
            return f"<{self.kind}>"
        path = self.path(self.plain)
        if "::" in path:
            return path.split("::", 1)[0]
        if path.startswith("code["):
            return "<unnamed>"
        if path.startswith("__napi_register__"):
            return "napi"
        return "<libc>"

    @property
    def family(self) -> str:
        crate = self.crate
        if crate in self.STANDARD:
            return "std"
        for prefix, family in self.FAMILIES.items():
            if crate.startswith(prefix):
                return family
        return crate

    @property
    def module(self) -> str:
        """Return the crate and its first module, the grain the report attributes code at."""
        path = self.path(self.plain)
        segments = [part for part in re.split(r"::", re.sub(r"<.*", "", path)) if part]
        return "::".join(segments[:2]) if len(segments) > 1 else self.crate

    @property
    def generic(self) -> str:
        """Return the name with every generic argument list elided, so one body's copies share it.

        A `<` that follows a name or `::` opens arguments (`Vec<T>`, `f::<T>`); any other opens a
        qualified path (`<T as Trait>::f`), which is kept with its arguments elided inside it.
        """
        kept: list[str] = []
        depth = 0
        name = self.plain
        for index, character in enumerate(name):
            before = name[index - 1] if index else ""
            if character == "<" and (depth or before.isalnum() or (before and before in "_:")):
                if not depth:
                    kept.append("<…>")
                depth += 1
                continue
            if character == ">" and before != "-" and depth:
                depth -= 1
                continue
            if not depth:
                kept.append(character)
        return "".join(kept)

    @property
    def serves(self) -> str | None:
        """Return the first non-standard crate a standard-library instantiation names."""
        if self.crate not in self.STANDARD:
            return None
        for match in self.SEGMENT.finditer(self.plain):
            crate = match.group(1)
            if crate not in self.STANDARD:
                return crate
        return None

    @classmethod
    def path(cls, name: str) -> str:
        """Return the path that owns `name`: `Type` in `<Type as Trait>::f`, else `name`."""
        if not name.startswith("<"):
            return name
        name = name.replace("->", "=")
        depth = 0
        for index, character in enumerate(name):
            if character == "<":
                depth += 1
            elif character == ">":
                depth -= 1
                if depth == 0:
                    return cls.qualified(name[1:index])
        return name

    @classmethod
    def qualified(cls, inner: str) -> str:
        depth = 0
        for index in range(len(inner)):
            character = inner[index]
            depth += {"<": 1, ">": -1, "(": 1, ")": -1, "[": 1, "]": -1}.get(character, 0)
            if depth == 0 and inner.startswith(" as ", index):
                own, trait = inner[:index], inner[index + 4 :]
                own = cls.path(cls.PREFIX.sub("", own))
                root = own.split("::", 1)[0] if "::" in own else ""
                if root and root not in cls.STANDARD:
                    return own
                return trait if "::" in trait else own
        return cls.path(cls.PREFIX.sub("", inner))
