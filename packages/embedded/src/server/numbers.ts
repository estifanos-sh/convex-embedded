import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { TableNumber } from "../lib/table";
import type { Behind } from "../../../../docs/spec/storage/ids.md";

const RESERVED = 10_000;
const HIGHEST = 0xffff_ffff;

/** {@link Behind} */
export class Numbers {
  constructor(private readonly db: Pick<GenericDatabaseReader<GenericDataModel>, "normalizeId">) {}

  read(table: string): number | undefined {
    const internal = new Uint8Array(16);
    for (let at = 1; RESERVED + at <= HIGHEST; at += 1) {
      if (this.db.normalizeId(table, TableNumber.encode(RESERVED + at, internal)) !== null)
        return RESERVED + at;
      if (at <= RESERVED && this.db.normalizeId(table, TableNumber.encode(at, internal)) !== null)
        return at;
    }
    return undefined;
  }
}
