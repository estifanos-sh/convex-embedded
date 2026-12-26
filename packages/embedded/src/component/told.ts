import type { Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { filedValidator, Thrown } from "../lib/write";
import { Paged } from "../server/paged";
import type { Answered } from "./sequenced/answers";
import { Taken } from "./sequenced/taken";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
import type { Resend } from "../../../../docs/spec/mutations/admission.yaml";

type Filed = Infer<ReturnType<typeof filedValidator>>;

/** {@link Refused}, {@link Resend} */
export class Told {
  static decode(this: void, told: Answered): Thrown {
    const { outcome, readyThrough, clock, at } = told;
    switch (outcome) {
      case "out-of-order":
        return { kind: "behind", readyThrough };
      case "clock":
        return { kind: "clock", clock: clock ?? 0, readyThrough };
      case "acked":
      case "taken":
      case "reclaimed":
      case "filed":
        return { kind: outcome, readyThrough };
      case "unbound":
        return { kind: "unbound" };
      case "merge":
      case "head":
      case "none":
      case "rejected":
      case "limitExceeded":
        if (at === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a receipt's answer names no commit timestamp");
        return { kind: "resent", at, receipt: Told.#filed(told), readyThrough };
      case "stale":
      case "reseal":
        throw hostedError("EMBEDDED_INVARIANT", `an admission row answered ${outcome}`);
    }
  }

  static #filed(this: void, { error, effects = {} }: Answered): Filed {
    if (error !== undefined) return { kind: "refused", error };
    const { inserts, schedules, uploads, revisions, gone } = effects;
    return {
      kind: "applied",
      receipt: {
        ...(inserts === undefined ? {} : { ids: Paged.encode(Taken.decode(inserts)) }),
        ...(schedules === undefined ? {} : { schedules }),
        ...(uploads === undefined ? {} : { uploads }),
        ...(revisions === undefined ? {} : { revisions }),
        ...(gone === undefined ? {} : { gone }),
      },
    };
  }
}
