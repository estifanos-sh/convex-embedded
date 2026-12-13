import type { GenericDocument } from "convex/server";
import type { Value } from "convex/values";

import { applyCuts } from "../component/sequenced/cut";
import { Lineage } from "../component/sequenced/lineage";
import { fieldValue } from "../schema/field";
import type { Seen } from "./bases";
import type { RunRequest } from "./batch";
import type { Walk } from "../../../../docs/spec/fields/log.yaml";

type Entry = RunRequest["records"][number];

/** {@link Walk} */
export class Chain {
  readonly #left: Map<string, Value | undefined>;

  constructor(carried: RunRequest["chain"] = []) {
    this.#left = new Map(carried.map(({ field, value }) => [field, value]));
  }

  bases(
    record: Entry,
    own: readonly {
      table: string;
      rowId: string;
      field: string;
      row?: GenericDocument | null | undefined;
    }[],
  ): { field: string; value: Value | undefined }[] {
    const rows = new Map(
      own.map((viewed) => [Lineage.ref(viewed.table, viewed.rowId, viewed.field), viewed]),
    );
    return (record.seen ?? []).flatMap(({ field, view }) => {
      const seen: Seen = view;
      if (seen.chained !== true) return [];
      if (!this.#left.has(field)) {
        const held = rows.get(field);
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

  step(record: Entry, bases: readonly { field: string; value: Value | undefined }[]): void {
    for (const { field, view } of record.seen ?? []) {
      const seen: Seen = view;
      if (seen.chained !== true) continue;
      const held = bases.find((entry) => entry.field === field)?.value;
      this.#left.set(field, applyCuts(applyCuts(held, seen.cuts), seen.through ?? []));
    }
  }

  left(field: string): Value | undefined {
    return this.#left.get(field);
  }
}
