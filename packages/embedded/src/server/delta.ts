import { hostedError } from "../lib/error";
import { Value } from "../client/value";
import type { Delta as DeltaLaw } from "../../../../docs/spec/mutations/nested.md";

/**
 * A collaborative value as an edit of the `B` it was written over ({@link DeltaLaw}): a text or
 * list as the run between its unchanged ends, an object as its changed fields, and anything else
 * whole, so a join holds what a write changed rather than the value it left.
 */
export type Delta =
  | { readonly set: unknown }
  | {
      readonly at: number;
      readonly cut: number;
      /** The length of the base it splices, which the base it is applied to must have. */
      readonly of: number;
      readonly put: string | unknown[];
    }
  | { readonly fields: Record<string, Delta>; readonly drop: string[] };

/** `value` as an object's fields, or `undefined` when it is no object. */
const fieldsOf = (value: unknown): Record<string, unknown> | undefined =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  !(value instanceof ArrayBuffer)
    ? { ...value }
    : undefined;

/** A high surrogate, which a cut never separates from the low one after it. */
const high = (text: string, at: number) => {
  const unit = text.charCodeAt(at);
  return unit >= 0xd800 && unit <= 0xdbff;
};

export class Deltas {
  /** `value` as an edit of `base`. */
  static of(this: void, base: unknown, value: unknown): Delta {
    if (typeof base === "string" && typeof value === "string") {
      let at = 0;
      const most = Math.min(base.length, value.length);
      while (at < most && base.charCodeAt(at) === value.charCodeAt(at)) at++;
      if (at > 0 && high(value, at - 1)) at--;
      let end = 0;
      while (
        end < most - at &&
        base.charCodeAt(base.length - 1 - end) === value.charCodeAt(value.length - 1 - end)
      )
        end++;
      if (end > 0 && high(value, value.length - end - 1)) end--;
      const put = value.slice(at, value.length - end);
      return { at, cut: base.length - at - end, of: base.length, put };
    }
    if (Array.isArray(base) && Array.isArray(value)) {
      let at = 0;
      const most = Math.min(base.length, value.length);
      while (at < most && Value.equal(base[at], value[at])) at++;
      let end = 0;
      while (
        end < most - at &&
        Value.equal(base[base.length - 1 - end], value[value.length - 1 - end])
      )
        end++;
      const put = value.slice(at, value.length - end);
      return { at, cut: base.length - at - end, of: base.length, put };
    }
    const [before, after] = [fieldsOf(base), fieldsOf(value)];
    if (before !== undefined && after !== undefined) {
      const fields: Record<string, Delta> = {};
      for (const [field, held] of Object.entries(after))
        if (!Value.equal(before[field], held))
          fields[field] = field in before ? Deltas.of(before[field], held) : { set: held };
      return { fields, drop: Object.keys(before).filter((field) => !(field in after)) };
    }
    return { set: value };
  }

  /** The bytes a join stores `value` or an edit in: its Convex JSON, as UTF-8. */
  static bytes(this: void, value: unknown): number {
    return new TextEncoder().encode(JSON.stringify(Value.json(value))).length;
  }

  /** `value` as the edit a join holds, or `undefined` when it is none. */
  static decode(this: void, value: unknown): Delta | undefined {
    const held = fieldsOf(value);
    if (held === undefined) return undefined;
    if ("set" in held) return { set: held.set };
    const { at, cut, of, put, fields, drop } = held;
    if (
      typeof at === "number" &&
      typeof cut === "number" &&
      typeof of === "number" &&
      (typeof put === "string" || Array.isArray(put))
    )
      return { at, cut, of, put };
    const edits = fieldsOf(fields);
    if (edits === undefined || !Array.isArray(drop)) return undefined;
    const decoded: Record<string, Delta> = {};
    for (const [field, edit] of Object.entries(edits)) {
      const inner = Deltas.decode(edit);
      if (inner === undefined) return undefined;
      decoded[field] = inner;
    }
    const dropped = drop.filter((field) => typeof field === "string");
    return dropped.length === drop.length ? { fields: decoded, drop: dropped } : undefined;
  }

  /** The value `delta` edits `base` into. */
  static apply(this: void, base: unknown, delta: Delta): unknown {
    if ("set" in delta) return delta.set;
    if ("at" in delta) {
      const { at, cut, of, put } = delta;
      if (typeof base === "string" && typeof put === "string" && base.length === of)
        return base.slice(0, at) + put + base.slice(at + cut);
      if (Array.isArray(base) && Array.isArray(put) && base.length === of)
        return [...base.slice(0, at), ...put, ...base.slice(at + cut)];
    } else {
      const out = fieldsOf(base);
      if (out !== undefined) {
        const held = { ...out };
        for (const field of delta.drop) delete out[field];
        for (const [field, edit] of Object.entries(delta.fields))
          out[field] = Deltas.apply(held[field], edit);
        return out;
      }
    }
    throw hostedError("EMBEDDED_INVARIANT", "A join's edit does not apply to its field's B.");
  }
}
