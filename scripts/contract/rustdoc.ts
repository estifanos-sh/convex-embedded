// A crate's API as rustdoc's JSON describes it, projected to item paths and signatures. Docs,
// spans, source order and rustdoc's numeric ids are dropped, and every type names the canonical
// path of what it resolves to, so only an edit to the API itself changes the result.
import { sortByOrder } from "./canonical.ts";

type Json = Record<string, any>;

const SKIP = new Set(["id", "span", "docs", "links", "crate_id", "has_body", "visibility"]);

export class Rustdoc {
  readonly #index: Json;
  readonly #paths: Json;
  readonly #root: string;
  readonly #private: boolean;

  constructor(document: Json, documentPrivate: boolean) {
    this.#index = document.index;
    this.#paths = document.paths;
    this.#root = String(document.root);
    this.#private = documentPrivate;
  }

  read(select: Set<string> | undefined): Json {
    const root = this.item(this.#root);
    if (select !== undefined) {
      root.body.items = root.body.items.filter((item: Json) => select.has(item.name));
    }
    return root;
  }

  item(key: string): Json {
    const item = this.#index[key];
    const [kind, inner] = Object.entries(item.inner as Json)[0];
    return { name: item.name, kind, attrs: item.attrs, body: this.body(kind, inner) };
  }

  body(kind: string, inner: Json): unknown {
    switch (kind) {
      case "module":
        return { items: this.items(inner.items) };
      case "struct":
        return {
          kind: this.fields(inner.kind),
          generics: this.clean(inner.generics),
          impls: this.impls(inner.impls),
        };
      case "enum":
        return {
          generics: this.clean(inner.generics),
          variants: inner.variants.map((variant: unknown) => this.item(String(variant))),
          impls: this.impls(inner.impls),
        };
      case "variant":
        return { kind: this.fields(inner.kind), discriminant: inner.discriminant };
      case "trait":
        return {
          items: this.items(inner.items),
          generics: this.clean(inner.generics),
          bounds: this.clean(inner.bounds),
        };
      case "use": {
        // A re-export from a private module is the only way its item is reachable, so the item it
        // names is projected in place.
        const target = String(inner.id);
        return {
          source: inner.source,
          glob: inner.is_glob,
          item: target in this.#index ? this.item(target) : null,
        };
      }
      default:
        return this.clean(inner);
    }
  }

  items(keys: unknown[]): unknown[] {
    return sortByOrder(
      keys.filter((key) => this.visible(String(key))).map((key) => this.item(String(key))),
    );
  }

  visible(key: string): boolean {
    const item = this.#index[key];
    return item !== undefined && (this.#private || item.visibility === "public");
  }

  impls(keys: unknown[]): unknown[] {
    const found: unknown[] = [];
    for (const key of keys) {
      const impl = this.#index[String(key)]?.inner?.impl;
      if (impl === undefined || impl === null || impl.is_synthetic || impl.blanket_impl !== null) {
        continue;
      }
      found.push(
        impl.trait === null
          ? { generics: this.clean(impl.generics), items: this.items(impl.items) }
          : { trait: this.clean(impl.trait), negative: impl.is_negative },
      );
    }
    return sortByOrder(found);
  }

  fields(kind: unknown): unknown {
    if (typeof kind !== "object" || kind === null || Array.isArray(kind)) return kind;
    const [shape, body] = Object.entries(kind as Json)[0];
    if (shape === "tuple") {
      return {
        tuple: body.map((key: unknown) => (key === null ? null : this.item(String(key as number)))),
      };
    }
    return { [shape]: { fields: this.items(body.fields), stripped: body.has_stripped_fields } };
  }

  clean(value: unknown): unknown {
    if (Array.isArray(value)) return value.map((entry) => this.clean(entry));
    if (typeof value !== "object" || value === null) return value;
    const cleaned: Json = {};
    for (const [key, entry] of Object.entries(value)) {
      if (!SKIP.has(key)) cleaned[key] = this.clean(entry);
    }
    const resolved = this.#paths[String((value as Json).id)];
    if ("path" in value && resolved !== undefined) cleaned.path = resolved.path.join("::");
    return cleaned;
  }
}
