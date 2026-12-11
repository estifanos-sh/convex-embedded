import { ConvexError } from "convex/values";

import { record } from "../../lib/record";
import type { Refused } from "../sequenced/answers";
import { Folder } from "./fold";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

/**
 * {@link Hold}: what a push's trial of a hold found, thrown out of the hold so every write it
 * made rolls back: every field held, or not, with the refusal of the call's own records where one
 * of them is what the fold refused. A field whose fold stopped short of the log's end, a row held
 * in one field and left in another, and a flip of a row past the call's own (another writer's, in
 * the backlog) are none of the call's records' refusal: the settle ends them. Its data is the
 * deployment's own, never a client's, as `embeddedOvertaken` is.
 */
export class Trial {
  /** `tried` thrown out of a replay, so it rolls back whole and its call reads what it found. */
  static encode(
    this: void,
    tried: { held: boolean; refused?: Refused },
  ): ConvexError<{ embeddedTrial: { held: boolean; refused?: Refused } }> {
    return new ConvexError({ embeddedTrial: tried });
  }

  /** The trial an error carries, or none for any other error. */
  static decode(this: void, error: unknown): { held: boolean; refused?: Refused } | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const trial = record(record(error.data)?.embeddedTrial);
    if (trial === undefined || typeof trial.held !== "boolean") return undefined;
    const refused = record(trial.refused);
    if (refused === undefined) return { held: trial.held };
    const code = refused.code;
    const reason = typeof refused.reason === "string" ? refused.reason : undefined;
    if (code === "EMBEDDED_INADMISSIBLE")
      return {
        held: trial.held,
        refused: {
          code,
          refusal: "limitExceeded",
          ...(reason === undefined ? {} : { reason }),
        },
      };
    if (code === "EMBEDDED_REJECTED")
      return { held: trial.held, refused: { code, ...(reason === undefined ? {} : { reason }) } };
    return { held: trial.held };
  }
}

/** What a hold's throw refuses of the call's own records: a flip of an own row (a fold's own
 * throw names its code alone, a backlog row's carries `embeddedFlip`), or a limit its patches
 * cross; none for a backlog's flip or a row held apart. */
const refusal = (error: unknown): Refused | undefined => {
  if (!(error instanceof ConvexError) || Folder.flipped(error) !== undefined) return undefined;
  const data = record(error.data);
  const code = data?.code;
  const reason =
    typeof data?.message === "string" ? data.message : "the call's own rows of a held field";
  if (code === "EMBEDDED_INADMISSIBLE") return { code, refusal: "limitExceeded", reason };
  if (code === "EMBEDDED_REJECTED" || code === "EMBEDDED_INVARIANT")
    return { code: "EMBEDDED_REJECTED", reason };
  return undefined;
};

/** {@link Hold} */
export const judged = (held: boolean, thrown?: unknown): { held: boolean; refused?: Refused } => {
  const refused = thrown === undefined ? undefined : refusal(thrown);
  return refused === undefined ? { held } : { held, refused };
};
