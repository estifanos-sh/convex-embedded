import { ConvexError } from "convex/values";

import { WIRE_REASON_CHARS } from "../contract/generated";
import { redacted } from "./error";
import { record } from "./record";
import type { Refusal } from "./write";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
import type { Budget } from "../../../../docs/spec/mutations/replay.yaml";

/** {@link Refused}, {@link Budget} */
export class Denial {
  static decode(this: void, error: unknown, requestId?: string): Refusal {
    const data = error instanceof ConvexError ? record(error.data) : undefined;
    if (
      data?.code === "EMBEDDED_INADMISSIBLE" &&
      (data.refusal === undefined || data.refusal === "limitExceeded")
    )
      return {
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        reason: Denial.#bounded(typeof data.message === "string" ? data.message : "limitExceeded"),
      };
    const disclosed = redacted(error, requestId);
    return {
      code: "EMBEDDED_REJECTED",
      reason: Denial.#bounded(disclosed.message),
      ...("data" in disclosed ? { data: disclosed.data } : {}),
    };
  }

  /** {@link Refused} */
  static encode(this: void, { reason, ...refusal }: Refusal): Refusal {
    return reason === undefined ? refusal : { ...refusal, reason: Denial.#bounded(reason) };
  }

  static #bounded(this: void, reason: string): string {
    return Array.from(reason).slice(0, WIRE_REASON_CHARS).join("");
  }
}
