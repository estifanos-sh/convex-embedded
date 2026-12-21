import { record } from "../lib/record";
import type { Asked } from "../../../../docs/spec/queries/pagination.yaml";

/** {@link Asked} */
export interface Pagination {
  numItems: number;
  cursor: string | null;
  opts: Record<string, unknown>;
}

/** {@link Asked} */
export class Paginated {
  static decode(this: void, args: Record<string, unknown>): Pagination | undefined {
    const opts = record(args.paginationOpts);
    const numItems = opts?.numItems;
    const cursor = opts?.cursor;
    if (
      opts === undefined ||
      typeof numItems !== "number" ||
      !Number.isSafeInteger(numItems) ||
      numItems < 1 ||
      (typeof cursor !== "string" && cursor !== null)
    )
      return undefined;
    return { numItems, cursor, opts };
  }
}
