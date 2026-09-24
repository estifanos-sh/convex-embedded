from typing import Any

from tool.contract.canonical import Canonical

type Json = dict[str, Any]


class Rustdoc:
    """A crate's API as rustdoc's JSON describes it, projected to item paths and signatures.

    Docs, spans, source order and rustdoc's numeric ids are dropped, and every type names the
    canonical path of what it resolves to, so only an edit to the API itself changes the result.
    `cfg(test)` and `testkit` items are absent because rustdoc builds without them.
    """

    SKIP = frozenset({"id", "span", "docs", "links", "crate_id", "has_body", "visibility"})

    def __init__(self, document: Json, *, private: bool) -> None:
        self.index: Json = document["index"]
        self.paths: Json = document["paths"]
        self.root = str(document["root"])
        self.private = private

    def read(self, select: frozenset[str] | None) -> Json:
        root = self.item(self.root)
        if select is not None:
            root["body"]["items"] = [
                item for item in root["body"]["items"] if item["name"] in select
            ]
        return root

    def item(self, key: str) -> Json:
        item = self.index[key]
        kind, inner = next(iter(item["inner"].items()))
        return {
            "name": item["name"],
            "kind": kind,
            "attrs": item["attrs"],
            "body": self.body(kind, inner),
        }

    def body(self, kind: str, inner: Json) -> object:
        match kind:
            case "module":
                body: object = {"items": self.items(inner["items"])}
            case "struct":
                body = {
                    "kind": self.fields(inner["kind"]),
                    "generics": self.clean(inner["generics"]),
                    "impls": self.impls(inner["impls"]),
                }
            case "enum":
                body = {
                    "generics": self.clean(inner["generics"]),
                    "variants": [self.item(str(variant)) for variant in inner["variants"]],
                    "impls": self.impls(inner["impls"]),
                }
            case "variant":
                body = {"kind": self.fields(inner["kind"]), "discriminant": inner["discriminant"]}
            case "trait":
                body = {
                    "items": self.items(inner["items"]),
                    "generics": self.clean(inner["generics"]),
                    "bounds": self.clean(inner["bounds"]),
                }
            case "use":
                # A re-export from a private module is the only way its item is reachable, so
                # the item it names is projected in place.
                target = str(inner["id"])
                body = {
                    "source": inner["source"],
                    "glob": inner["is_glob"],
                    "item": self.item(target) if target in self.index else None,
                }
            case _:
                body = self.clean(inner)
        return body

    def items(self, keys: list[int]) -> list[object]:
        return sorted(
            (self.item(str(key)) for key in keys if self.visible(str(key))),
            key=Canonical.order,
        )

    def visible(self, key: str) -> bool:
        item = self.index.get(key)
        return item is not None and (self.private or item["visibility"] == "public")

    def impls(self, keys: list[int]) -> list[object]:
        found: list[object] = []
        for key in keys:
            impl = self.index.get(str(key), {}).get("inner", {}).get("impl")
            if impl is None or impl["is_synthetic"] or impl["blanket_impl"] is not None:
                continue
            if impl["trait"] is None:
                found.append(
                    {"generics": self.clean(impl["generics"]), "items": self.items(impl["items"])},
                )
            else:
                found.append({"trait": self.clean(impl["trait"]), "negative": impl["is_negative"]})
        return sorted(found, key=Canonical.order)

    def fields(self, kind: object) -> object:
        if not isinstance(kind, dict):
            return kind
        shape, body = next(iter(kind.items()))
        if shape == "tuple":
            return {"tuple": [None if key is None else self.item(str(key)) for key in body]}
        return {
            shape: {"fields": self.items(body["fields"]), "stripped": body["has_stripped_fields"]},
        }

    def clean(self, value: object) -> object:
        if isinstance(value, list):
            return [self.clean(entry) for entry in value]
        if not isinstance(value, dict):
            return value
        cleaned = {key: self.clean(entry) for key, entry in value.items() if key not in self.SKIP}
        resolved = self.paths.get(str(value.get("id")))
        if "path" in value and resolved is not None:
            cleaned["path"] = "::".join(resolved["path"])
        return cleaned
