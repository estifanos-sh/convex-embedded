import type { Doc } from "../server";
import type { Reads } from "./store";
import { type Version, sameVersion } from "./version";

export interface Further {
  bodies(
    field: string,
    incs: readonly number[],
    version: Version,
  ): Promise<readonly Doc<"chunkBodies">[] | undefined>;
}

export class FurtherReads implements Further {
  constructor(private readonly reads: Reads) {}

  async bodies(
    field: string,
    incs: readonly number[],
    version: Version,
  ): Promise<readonly Doc<"chunkBodies">[] | undefined> {
    const control = await this.reads.head(field);
    if (control === null || !sameVersion(control.version, version)) return undefined;
    return (await this.reads.parts(field, incs)).flat();
  }
}
