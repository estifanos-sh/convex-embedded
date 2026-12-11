import { type Infer, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../lib/writer";
import { Bytes } from "./bytes";
import { Paged } from "../../server/paged";
import type { Keyed } from "./answers";
import type {
  Claim as ClaimLaw,
  Reminted,
} from "../../../../../docs/spec/mutations/admission.yaml";

/** What a push carries of the mutation a record ran, which its claim names. */
export const envelopeValidator = () =>
  v.object({
    replicaId: v.string(),
    /** The replica's one counter across its fields: the record's. */
    mutationId: v.number(),
    logicalFingerprint: v.string(),
    runtime: v.string(),
    functionName: v.string(),
    args: v.any(),
    idPaths: v.any(),
    mutationTime: v.number(),
    randomSeed: v.bytes(),
    localSchedules: v.any(),
    uploads: v.any(),
    revisionCheckpoints: v.any(),
    inserts: v.string(),
  });
export type Envelope = Infer<ReturnType<typeof envelopeValidator>>;

/** {@link ClaimLaw} */
export class Claim {
  /** {@link ClaimLaw} */
  static rows(
    this: void,
    pushed: { readonly fields: readonly { readonly row: ArrayBuffer }[] },
  ): ArrayBuffer[] {
    return pushed.fields.map(({ row }) => row);
  }

  /** {@link Reminted} */
  static keyed(
    this: void,
    pushed: {
      readonly held?:
        | readonly {
            readonly field: string;
            readonly rows: readonly {
              readonly address: readonly string[];
              readonly row: ArrayBuffer;
            }[];
          }[]
        | undefined;
    },
  ): Keyed | undefined {
    const entries = (pushed.held ?? []).flatMap(({ field, rows }, at) =>
      rows.map(({ address, row }) => ({ at, field, address: [...address], row })),
    );
    return entries.length === 0 ? undefined : Paged.encode(entries);
  }

  /** {@link Reminted} */
  static keep(this: void, pushed: Parameters<typeof Claim.keyed>[0]): { keyed?: Keyed } {
    const keyed = Claim.keyed(pushed);
    return keyed === undefined ? {} : { keyed };
  }

  static of(this: void, push: Envelope, rows: readonly ArrayBuffer[]): string {
    const text = (part: string) => new TextEncoder().encode(part);
    const value = (part: unknown) => Writer.encode((out) => out.value(part));
    const hasher = new Hasher(Domain.RECORD_CLAIM)
      .bytes(text(push.replicaId))
      .fixed(Bytes.u64(push.mutationId))
      .bytes(text(push.logicalFingerprint))
      .bytes(text(push.runtime))
      .bytes(text(push.functionName))
      .bytes(value(push.args))
      .bytes(value(push.idPaths))
      .fixed(Bytes.u64(push.mutationTime))
      .bytes(Bytes.of(push.randomSeed))
      .bytes(value(push.localSchedules))
      .bytes(value(push.uploads))
      .bytes(value(push.revisionCheckpoints))
      .bytes(value(push.inserts));
    for (const row of rows) hasher.bytes(Bytes.of(row));
    return Hex.encode(hasher.finish());
  }
}
