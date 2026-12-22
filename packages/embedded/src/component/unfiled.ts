import { ConvexError, type Value } from "convex/values";

import type { Refused } from "./sequenced/answers";
import type { Deferral } from "../server/batch";
import { record } from "../lib/record";
import { decodeValue } from "../runtime/context/values";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Resent } from "../../../../docs/spec/sync/push.yaml";

/** {@link Hold}, {@link Resent} */
export type Unfile =
  | { readonly kind: "stale" | "again" | "prepare" }
  | { readonly kind: "prepared"; readonly step: Value }
  | {
      readonly kind: "refused";
      readonly error: Refused;
      readonly audiences?: readonly Deferral["root"][];
    };

/** {@link Unfile} */
export class Unfiled {
  static encode(this: void, unfile: Unfile): ConvexError<{ embeddedUnfiled: Value }> {
    return new ConvexError({
      embeddedUnfiled:
        unfile.kind === "prepared"
          ? { kind: unfile.kind, step: unfile.step }
          : unfile.kind === "refused"
            ? {
                kind: unfile.kind,
                error: Unfiled.#error(unfile.error),
                audiences: (unfile.audiences ?? []).map(({ table, row, refuse, message }) => ({
                  table,
                  row,
                  refuse: [...refuse],
                  message,
                })),
              }
            : { kind: unfile.kind },
    });
  }

  static decode(this: void, error: unknown): Unfile | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data = record(record(error.data)?.embeddedUnfiled);
    switch (data?.kind) {
      case "stale":
      case "again":
      case "prepare":
        return { kind: data.kind };
      case "prepared": {
        const step = decodeValue(data.step);
        return step === undefined ? undefined : { kind: data.kind, step };
      }
      case "refused": {
        const error = Unfiled.#refused(data.error);
        const audiences = Unfiled.#audiences(data.audiences);
        return error === undefined || audiences === undefined
          ? undefined
          : { kind: data.kind, error, audiences };
      }
      default:
        return undefined;
    }
  }

  static #error(this: void, { code, refusal, reason, data }: Refused): Value {
    const value = decodeValue(data);
    return {
      code,
      ...(refusal === undefined ? {} : { refusal }),
      ...(reason === undefined ? {} : { reason }),
      ...(value === undefined ? {} : { data: value }),
    };
  }

  static #audiences(this: void, input: unknown): Deferral["root"][] | undefined {
    if (input === undefined) return [];
    if (!Array.isArray(input)) return undefined;
    const out: Deferral["root"][] = [];
    for (const each of input) {
      const root = record(each);
      const refuse: Deferral["root"]["refuse"] = [];
      for (const rooted of Array.isArray(root?.refuse) ? root.refuse : [undefined])
        if (rooted === "keyed" || rooted === "keyless" || rooted === "unrooted")
          refuse.push(rooted);
        else return undefined;
      if (
        typeof root?.table !== "string" ||
        typeof root.row !== "string" ||
        typeof root.message !== "string"
      )
        return undefined;
      out.push({ table: root.table, row: root.row, refuse, message: root.message });
    }
    return out;
  }

  static #refused(this: void, input: unknown): Refused | undefined {
    const error = record(input);
    const reason = typeof error?.reason === "string" ? { reason: error.reason } : {};
    const data = error?.data === undefined ? {} : { data: error.data };
    if (error?.code === "EMBEDDED_REJECTED") return { code: error.code, ...reason, ...data };
    if (error?.code === "EMBEDDED_INADMISSIBLE" && error.refusal === "limitExceeded")
      return { code: error.code, refusal: error.refusal, ...reason, ...data };
    return undefined;
  }
}
