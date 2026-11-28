/**
 * The `raw` check's columns past half a document ({@link Parted}), each a value an `adoptions` row
 * holds that no single chunk document can: a caption of 600 KB and one at the longest a row holds
 * once edited (`LONGEST`), a list item of 14 arrays of 8,192 int64s near −2⁶³ (its codec 1.26 MB,
 * past its 1.03 MB as Convex measures it) at the list's head and past it, a set of two
 * 524,000-byte members beside a short one, and a set of three 300 KB members, whose names alone
 * pass half a directory.
 */
import type { Value } from "convex/values";

import type { Parted } from "../../../../docs/spec/fields/log.yaml";

/** The row's 1 MiB less what it holds beside the caption's text once edited, at its longest: the
 * object 2, `_id` 43, `_creationTime` 23, `run` 22, the caption's keys and quotes 20 and its `note`
 * 8, `items` 8, `members` 10, and `embedded`'s three version entries 162. */
const LONGEST = 1_048_576 - 298;

const SHAPES = ["caption", "longest", "head", "tail", "pair", "thirds"] as const;
export type Shape = (typeof SHAPES)[number];

/** The column a value of each shape is written to. */
export type Column = "caption" | "items" | "members";

const lows = (at: number): bigint[] =>
  Array.from({ length: 8192 }, (_, n) => -(2n ** 63n) + BigInt(at * 8192 + n));

export class Large {
  constructor(readonly shape: Shape) {}

  static decode(this: void, input: string): Large | undefined {
    const shape = SHAPES.find((each) => each === input);
    return shape === undefined ? undefined : new Large(shape);
  }

  static get all(): Large[] {
    return SHAPES.map((shape) => new Large(shape));
  }

  get column(): Column {
    switch (this.shape) {
      case "caption":
      case "longest":
        return "caption";
      case "head":
      case "tail":
        return "items";
      case "pair":
      case "thirds":
        return "members";
    }
  }

  /** The value written plainly to its column. */
  get value(): Value {
    switch (this.shape) {
      case "caption":
        return { caption: "a".repeat(600_000) };
      case "longest":
        return { caption: "a".repeat(LONGEST) };
      case "head":
        return [Array.from({ length: 14 }, (_, at) => lows(at))];
      case "tail":
        return [[[0n]], Array.from({ length: 14 }, (_, at) => lows(at))];
      case "pair":
        return ["a", "b".repeat(524_000), "c".repeat(524_000)];
      case "thirds":
        return ["a", "b", "c"].map((char) => char.repeat(300_000));
    }
  }

  /** `value` as the device's next edit (`notes:adopt`) leaves it. */
  get edited(): Value {
    switch (this.shape) {
      case "caption":
        return { caption: "a".repeat(600_000), note: "n" };
      case "longest":
        return { caption: "a".repeat(LONGEST), note: "n" };
      case "head":
      case "tail":
      case "pair":
      case "thirds": {
        const value = this.value;
        if (!Array.isArray(value)) return value;
        return [...value, this.column === "items" ? [[1n]] : "z"];
      }
    }
  }
}
