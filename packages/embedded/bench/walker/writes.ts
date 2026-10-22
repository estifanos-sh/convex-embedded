/**
 * The write law's own walks on the TypeScript side (the quadratics audit's Q3 and Q7), each a
 * one-change write against a base of `n`:
 *
 * - `compile` (Q3): a text of `n` scalars written with one more in its middle, through the
 *   deployment's compile of a text field (`Compile.changes`), counted in the code units it reads
 *   (`charCodeAt`, `codePointAt`) per 100 scalars: each string once, the floor of a law that must
 *   find the shared ends.
 * - `device` (Q3): the same write through the device's law (`Diff.edits` on its field), counted the
 *   same way beside its render of the base.
 * - `assigns` (Q7): one plain key of a map of `n` changed, counted in the key comparisons the write
 *   law's map walk makes past the bounds check's (`Fits` visits an object's fields in key order, as
 *   Rust's does): none past what sorts its changes.
 */
import type { Value } from "convex/values";

import { Compile } from "../../src/component/sequenced/compile";
import { Diff } from "../../src/sequence/diff";
import { Fits } from "../../src/sequence/fits";
import { Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { Values } from "../../src/sequence/values";
import { Field } from "../../src/sequence/v2/field";
import { Mint } from "../../src/sequence/v2/mint";
import { Op } from "../../src/sequence/v2/ops";
import { Tag } from "../../src/sequence/v2/tag";

const typist = Writer.replica("costs typist");

/** A field of `kind` holding `value`, written as its first record. */
function holding(kind: Kind, value: Value): Field {
  const field = new Field(kind);
  field.resolve(
    Diff.edits(field, value, typist, 0),
    { writer: typist, base: 0, pin: 0, seq: 1, own: true, names: false },
    new Mint(typist, 0),
  );
  return field;
}

/** The code units `work` reads through `charCodeAt` and `codePointAt`. */
function units(work: () => void): number {
  const { charCodeAt, codePointAt } = String.prototype;
  let read = 0;
  String.prototype.charCodeAt = function (this: string, at: number): number {
    read += 1;
    return charCodeAt.call(this, at);
  };
  String.prototype.codePointAt = function (this: string, at: number): number | undefined {
    read += 1;
    return codePointAt.call(this, at);
  };
  try {
    work();
  } finally {
    String.prototype.charCodeAt = charCodeAt;
    String.prototype.codePointAt = codePointAt;
  }
  return read;
}

/** A text of `n` scalars, and it with one more in its middle. */
function texts(n: number): readonly [string, string] {
  const base = "ab".repeat(n >> 1);
  return [base, `${base.slice(0, n >> 1)}k${base.slice(n >> 1)}`];
}

export class WriteCost {
  /** Code units the compile of a text field's one-scalar write reads, per 100 scalars of it. */
  static compile(this: void, n: number): number {
    const [base, written] = texts(n);
    const read = units(() => Compile.changes("text", base, undefined, written));
    return Math.round((read * 100) / n);
  }

  /** Code units the device's write law reads for the same write, per 100 scalars of the text. */
  static device(this: void, n: number): number {
    const [base, written] = texts(n);
    const field = holding({ kind: "text" }, base);
    if (field.value() !== base) throw new RangeError("the text holds another value");
    const read = units(() => Diff.edits(field, written, typist, n + 1));
    return Math.round((read * 100) / n);
  }

  /** Key comparisons one changed plain key of a map of `n` makes the write law's map walk take. */
  static assigns(this: void, n: number): number {
    const name = (at: number): string => `k${String(at).padStart(8, "0")}`;
    const held: { [key: string]: Value } = {};
    const field = new Field({ kind: "map", fields: [] });
    for (let at = 0; at < n; at++) {
      const [key, value] = [name(at), `value ${at}`];
      held[key] = value;
      field.apply(
        new Op([], { kind: "keyed", op: { kind: "assign", key, value } }),
        new Tag(at + 1, 0),
        undefined,
      );
    }
    const written = { ...held, [name(n >> 1)]: "anew" };
    const compare = Values.compare;
    let compared = 0;
    Values.compare = (left, right) => {
      compared += 1;
      return compare(left, right);
    };
    let checked = 0;
    try {
      Fits.check({ kind: "map", fields: [] }, written);
      checked = compared;
      if (Diff.edits(field, written, typist, n + 1).length !== 1)
        throw new RangeError("the write authors more than one edit");
    } finally {
      Values.compare = compare;
    }
    return compared - 2 * checked;
  }
}
