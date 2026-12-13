import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";

/** The fold's digests of what a record is expected to leave of a held field. */
export interface Expected {
  readonly digest: string;
  readonly unminted?: string;
  readonly spelled?: string;
}

/** The run's digests of what its handler left of the field. */
export interface Left {
  readonly digest: string;
  readonly spelled?: string;
  readonly names?: true;
}

/** {@link Respelled}: how what a run left of a held field matches what its fold expected, by
 * digest alone, the one rule the run omits the value by and the fold reads it by. */
export class Matched {
  static decode(
    this: void,
    left: Left,
    head: Expected,
  ): "kept" | "unminted" | "respelled" | undefined {
    if (left.digest === head.digest) return "kept";
    if (left.digest === head.unminted) return "unminted";
    if ((left.spelled ?? left.digest) === (head.spelled ?? head.digest) && left.names !== true)
      return "respelled";
    return undefined;
  }
}
