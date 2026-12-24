import { fieldRefusal, Value } from "../client/value";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import type { Returned } from "../lib/returned";
import { DocumentSize } from "../lib/size";
import { Intact } from "./intact";
import type { Lent } from "./lent";
import type { Bounded } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Returned as Wrote } from "../../../../docs/spec/fields/disclosure.yaml";

const INT64 = 2n ** 63n;

/** {@link Wrote} */
export interface Original {
  readonly name: string;
  readonly tops: ReadonlySet<string>;
  readonly lent: Lent;
  readonly intact: Intact | undefined;
}

/** {@link Wrote}, {@link Bounded} */
export class Walked {
  readonly value: unknown;
  readonly intact = new Set<string>();
  readonly #size = new DocumentSize();
  #suspect = false;

  constructor(
    result: unknown,
    private readonly returned: Pick<Returned, "read">,
    private readonly handed: (row: object) => Original | undefined,
  ) {
    this.value = this.#read(result, 0);
  }

  /** {@link Bounded} */
  get suspect(): { readonly value: unknown } | undefined {
    return this.#suspect || this.#size.bytes > LIMITS.functionResultBytes
      ? { value: Walked.#whole(this.value) }
      : undefined;
  }

  #read(value: unknown, depth: number): unknown {
    if (typeof value !== "object") {
      this.#size.node(value);
      if (
        typeof value === "bigint"
          ? value < -INT64 || value >= INT64
          : typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean"
      )
        this.#suspect = true;
      return value;
    }
    if (value instanceof ArrayBuffer) {
      this.#size.node(value);
      return new Uint8Array(value).slice().buffer;
    }
    if (value === null) {
      this.#size.node(value);
      return value;
    }
    if (depth >= LIMITS.valueNesting) this.#suspect = true;
    if (Array.isArray(value)) {
      this.#size.node(value);
      const items: readonly unknown[] = value;
      let held = 0;
      const copied = items.map((item) => {
        held += 1;
        return this.#read(item, depth + 1);
      });
      if (held !== copied.length || held > LIMITS.arrayItems) this.#suspect = true;
      return copied;
    }
    if (Value.plain(value) === undefined) {
      this.#suspect = true;
      return value;
    }
    const original = this.handed(value);
    const intact = original?.lent.shown === undefined ? undefined : original.intact;
    if (original !== undefined && intact !== undefined) {
      for (const top of original.tops)
        if (original.lent.handed(top)) this.returned.read(original.name, top);
      this.intact.add(intact.rowId);
      if (Limit.held(intact.fields, depth, this.#size) !== undefined) this.#suspect = true;
      return intact;
    }
    this.#size.node(value);
    return this.#copy(value, original, depth);
  }

  #copy(value: object, original: Original | undefined, depth: number): Record<string, unknown> {
    const fields: { readonly key: string; readonly value: unknown }[] = [];
    const shown = original?.lent.shown;
    let ordered = true;
    for (const key of Reflect.ownKeys(value)) {
      if (typeof key !== "string") continue;
      if (shown === undefined && !Object.prototype.propertyIsEnumerable.call(value, key)) continue;
      if (original?.tops.has(key) === true && original.lent.handed(key))
        this.returned.read(original.name, key);
      const held: unknown = shown === undefined ? Reflect.get(value, key) : shown(key);
      const last = fields.at(-1);
      if (last !== undefined && last.key > key) ordered = false;
      fields.push({ key, value: held });
    }
    if (!ordered) fields.sort((a, b) => (a.key < b.key ? -1 : 1));
    const copied: Record<string, unknown> = {};
    let count = 0;
    for (const field of fields) {
      if (field.value === undefined) continue;
      count += 1;
      this.#size.key(field.key);
      if (field.key.length > LIMITS.fieldNameLength || fieldRefusal(field.key) !== undefined)
        this.#suspect = true;
      Value.put(copied, field.key, this.#read(field.value, depth + 1));
    }
    if (count > LIMITS.objectFields) this.#suspect = true;
    return copied;
  }

  static #whole(this: void, value: unknown): unknown {
    if (value instanceof Intact) return Walked.#whole({ ...value.fields });
    if (Array.isArray(value)) return value.map(Walked.#whole);
    const fields = value instanceof ArrayBuffer ? undefined : Value.plain(value);
    if (fields === undefined) return value;
    const whole: Record<string, unknown> = {};
    for (const key of Object.keys(fields).sort()) Value.put(whole, key, Walked.#whole(fields[key]));
    return whole;
  }
}
