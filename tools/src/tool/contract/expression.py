from dataclasses import dataclass
import re
from typing import ClassVar, Self


@dataclass(frozen=True, slots=True)
class Expression:
    """One type expression of the binding declaration: a scalar or a declared name, wrapped.

    `kind` is `scalar`, `named`, `list`, `map` or `option`; a wrapper carries the expression it
    wraps as `inner`, outermost first, so `Scalar[]?` is an option of a list of `Scalar`. A
    `document` is a value the artifact keeps as the bytes it arrived in, never building it, and
    `records` is bytes an answer writes from the buffers a page's rows were built in.
    """

    SCALARS: ClassVar[frozenset[str]] = frozenset(
        {
            "bool",
            "flag",
            "u32",
            "i64",
            "f64",
            "bigint",
            "str",
            "bytes",
            "records",
            "value",
            "document",
        },
    )
    NAME: ClassVar[re.Pattern[str]] = re.compile(r"[A-Za-z][A-Za-z0-9]*")
    SUFFIXES: ClassVar[dict[str, str]] = {"[]": "list", "{}": "map", "?": "option"}

    kind: str
    name: str = ""
    inner: Expression | None = None

    @classmethod
    def decode(cls, text: str) -> Self | None:
        for suffix, kind in cls.SUFFIXES.items():
            if text.endswith(suffix):
                inner = cls.decode(text.removesuffix(suffix))
                if inner is None or (kind == "option" and inner.kind == "option"):
                    return None
                return cls(kind, inner=inner)
        if not cls.NAME.fullmatch(text):
            return None
        return cls("scalar" if text in cls.SCALARS else "named", name=text)

    @property
    def wrapped(self) -> Expression:
        if self.inner is None:
            raise AssertionError(self)
        return self.inner

    @property
    def names(self) -> set[str]:
        """Return every declared name the expression refers to."""
        if self.inner is not None:
            return self.inner.names
        return {self.name} if self.kind == "named" else set()
