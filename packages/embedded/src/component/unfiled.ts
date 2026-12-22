import { ConvexError, type Value } from "convex/values";

import type { Refused } from "./sequenced/answers";
import type { Claim, Deferral } from "../server/batch";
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
      /** docs/spec/fields/log.yaml, Prepared */
      readonly argued?: readonly { readonly argument: string; readonly digest: string }[];
      /** docs/spec/files/storage.yaml, Replayed */
      readonly files?: readonly Claim[];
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
                ...(unfile.argued === undefined
                  ? {}
                  : {
                      argued: unfile.argued.map(({ argument, digest }) => ({ argument, digest })),
                    }),
                ...(unfile.files === undefined
                  ? {}
                  : {
                      files: unfile.files.map(({ ordinal, storageId, sha256, size }) => ({
                        ordinal,
                        storageId,
                        sha256,
                        size,
                      })),
                    }),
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
        const argued = Unfiled.#argued(data.argued);
        const files = Unfiled.#files(data.files);
        return error === undefined || audiences === undefined || argued === null || files === null
          ? undefined
          : {
              kind: data.kind,
              error,
              audiences,
              ...(argued === undefined ? {} : { argued }),
              ...(files === undefined ? {} : { files }),
            };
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

  /** `null` where `input` is no list of argued digests. */
  static #argued(
    this: void,
    input: unknown,
  ): { argument: string; digest: string }[] | null | undefined {
    if (input === undefined) return undefined;
    if (!Array.isArray(input)) return null;
    const out: { argument: string; digest: string }[] = [];
    for (const each of input) {
      const argued = record(each);
      if (typeof argued?.argument !== "string" || typeof argued.digest !== "string") return null;
      out.push({ argument: argued.argument, digest: argued.digest });
    }
    return out;
  }

  /** `null` where `input` is no list of file claims. */
  static #files(this: void, input: unknown): Claim[] | null | undefined {
    if (input === undefined) return undefined;
    if (!Array.isArray(input)) return null;
    const out: Claim[] = [];
    for (const each of input) {
      const claim = record(each);
      if (
        typeof claim?.ordinal !== "number" ||
        typeof claim.storageId !== "string" ||
        typeof claim.sha256 !== "string" ||
        typeof claim.size !== "number"
      )
        return null;
      out.push({
        ordinal: claim.ordinal,
        storageId: claim.storageId,
        sha256: claim.sha256,
        size: claim.size,
      });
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
