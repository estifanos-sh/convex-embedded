import { ConvexError } from "convex/values";

import { record } from "../../lib/record";
import type { Refused } from "../sequenced/answers";
import { Folder } from "./fold";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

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
