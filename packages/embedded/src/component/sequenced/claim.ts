import { type Infer, v } from "convex/values";

import { Paged } from "../../server/paged";
import type { Keyed } from "./answers";
import type { Claim, Reminted } from "../../../../../docs/spec/mutations/admission.yaml";

export const envelopeValidator = () =>
  v.object({
    replicaId: v.string(),
    mutationId: v.number(),
    randomSeed: v.bytes(),
    inserts: v.string(),
  });
/** {@link Claim} */
export type Envelope = Infer<ReturnType<typeof envelopeValidator>>;

/** {@link Reminted} */
export function keyedRows(pushed: {
  readonly held?:
    | readonly {
        readonly field: string;
        readonly rows: readonly {
          readonly address: readonly string[];
          readonly row: ArrayBuffer;
        }[];
      }[]
    | undefined;
}): Keyed | undefined {
  const entries = (pushed.held ?? []).flatMap(({ field, rows }, at) =>
    rows.map(({ address, row }) => ({ at, field, address: [...address], row })),
  );
  return entries.length === 0 ? undefined : Paged.encode(entries);
}

/** {@link Reminted} */
export function keptRows(pushed: Parameters<typeof keyedRows>[0]): { keyed?: Keyed } {
  const keyed = keyedRows(pushed);
  return keyed === undefined ? {} : { keyed };
}
