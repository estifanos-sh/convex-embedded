/**
 * Where a push reads the chunks a correction needs past its check's (build5.md §4.2).
 */
import type { Doc } from "../server";
import type { Reads } from "./store";
import { type Version, sameVersion } from "./version";

/** Where a push reads the chunks a correction needs past its check's, on a stale snapshot:
 * none when the control there is not at `version`. */
export interface Further {
  bodies(
    field: string,
    incs: readonly number[],
    version: Version,
  ): Promise<readonly Doc<"chunkBodies">[] | undefined>;
}

/** {@link Further} on a reader's own snapshot. */
export class FurtherReads implements Further {
  constructor(private readonly reads: Reads) {}

  async bodies(
    field: string,
    incs: readonly number[],
    version: Version,
  ): Promise<readonly Doc<"chunkBodies">[] | undefined> {
    const control = await this.reads.head(field);
    if (control === null || !sameVersion(control.version, version)) return undefined;
    const out: Doc<"chunkBodies">[] = [];
    for (const inc of incs) {
      const doc = await this.reads.body(field, inc);
      if (doc !== null) out.push(doc);
    }
    return out;
  }
}
