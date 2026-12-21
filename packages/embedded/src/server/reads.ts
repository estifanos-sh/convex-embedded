import { hostedError } from "../lib/error";
import { IndexKey } from "./key";
import type { Range } from "./range";
import type { Stand } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Stand} */
export class Reads {
  constructor(private readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>) {}

  fields(table: string, index: string, range: Range): string[] {
    const declared = this.indexes.get(table)?.get(index);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown index ${table}.${index}.`);
    return IndexKey.fields(declared).slice(range.equal.length);
  }
}
