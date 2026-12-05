import type { GenericDocument } from "convex/server";
import type { Value } from "convex/values";

import { Cuts } from "../component/sequenced/cut";
import { fieldValue } from "../schema/field";
import type { Bases, Seen } from "./bases";
import type { RunRequest } from "./batch";
import type { Walk } from "../../../../docs/spec/fields/log.yaml";

type Entry = RunRequest["records"][number];

/** {@link Walk}: what each chained field's record before it left, which the next record's base is,
 * carried from a run that ended into the next one the same walk's views form. */
export class Chain {
  readonly #left: Map<string, Value | undefined>;

  constructor(carried: RunRequest["chain"] = []) {
    this.#left = new Map(carried.map(({ field, value }) => [field, value]));
  }

  /** The base of each chained field `record` views: what the record before it left, else its
   * row's stored value, `own` each field it views in their order, the fields it names and then
   * those beside them ({@link Bases.beside}), with the row it lies in. */
  bases(
    record: Entry,
    own: readonly { field: string; row?: GenericDocument | null | undefined }[],
  ): { field: string; value: Value | undefined }[] {
    return record.seen.flatMap(({ field, view }, j) => {
      const seen: Seen = view;
      if (seen.chained !== true) return [];
      if (!this.#left.has(field)) {
        const held = own[j];
        this.#left.set(
          field,
          held?.row === undefined || held.row === null
            ? undefined
            : fieldValue(held.row, held.field),
        );
      }
      return [{ field, value: this.#left.get(field) }];
    });
  }

  /** What `record` left on each chained field, read from the bases `bases` answered it. */
  step(record: Entry, bases: readonly { field: string; value: Value | undefined }[]): void {
    for (const { field, view } of record.seen) {
      const seen: Seen = view;
      if (seen.chained !== true) continue;
      const held = bases.find((entry) => entry.field === field)?.value;
      this.#left.set(field, Cuts.apply(Cuts.apply(held, seen.cuts), seen.through ?? []));
    }
  }

  /** What the last record stepped on `field` left. */
  left(field: string): Value | undefined {
    return this.#left.get(field);
  }
}
