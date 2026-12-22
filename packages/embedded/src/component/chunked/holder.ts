import { type Infer, type OptionalProperty, v, type Value, type VAny } from "convex/values";

import { inadmissible } from "../../lib/error";
import { DocumentSize } from "../../lib/size";
import { Paged } from "../../server/paged";
import type { Room } from "../room";
import { Folder, type Roomed, type Taken } from "./fold";
import { ensureKind, kindValidator } from "./kind";
import { framedValidator, Patched } from "./patched";
import type { Store } from "./store";
import { adoptValidator, pairValidator, versionValidator } from "./version";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Cut } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Hold} */
export const ownedValidator = () =>
  v.object({
    writer: v.string(),
    records: v.bytes(),
    seed: v.optional(v.string()),
    pair: v.optional(pairValidator()),
    principal: v.optional(v.string()),
  });

export const askedValidator = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
  kind: kindValidator(),
  value: v.optional(v.any()),
  rest: v.number(),
  entry: v.optional(versionValidator()),
  own: v.optional(v.array(ownedValidator())),
  /** docs/spec/sync/peers.yaml, Ranked */
  room: v.optional(v.string()),
});

/** {@link Hold} */
export const heldFieldValidator = () =>
  v.object({
    ...askedValidator(),
    unstarted: v.optional(v.literal(true)),
    named: v.optional(
      v.object({ writer: v.string(), index: v.number(), version: versionValidator() }),
    ),
    read: v.optional(v.any()),
    digest: v.optional(v.string()),
    viewed: v.optional(v.number()),
    moved: v.optional(v.literal(true)),
    left: v.optional(v.string()),
    framed: v.optional(framedValidator()),
    logged: v.number(),
  });
export type HeldField = Infer<ReturnType<typeof heldFieldValidator>>;

/** {@link Hold} */
export const heldValidator = <Optional extends OptionalProperty>(value: VAny<Value, Optional>) =>
  v.union(
    v.object({ kind: v.literal("idle") }),
    v.object({
      kind: v.literal("folded"),
      value,
      version: versionValidator(),
      adopt: v.optional(adoptValidator()),
      shown: v.boolean(),
      entered: v.boolean(),
      records: v.number(),
      flipped: v.number(),
      more: v.boolean(),
    }),
    v.object({ kind: v.literal("collected"), flipped: v.number(), more: v.boolean() }),
  );
export type Held = Infer<ReturnType<typeof heldValidator<"optional">>>;

export interface Folded {
  readonly answers: readonly { readonly folded: Held; readonly held: boolean }[];
  readonly taken: readonly Taken[][];
  readonly reserve: { readonly bytesWritten: number; readonly documentsWritten: number };
}

/** {@link Hold} {@link Cut} */
export class Holder {
  constructor(
    private readonly store: Store,
    private readonly order: Roomed,
    private readonly rendered?: Room,
  ) {}

  async run(pages: readonly (readonly HeldField[])[]): Promise<Folded> {
    const answers: { folded: Held; held: boolean }[] = [];
    const rowed: { rowId: string; logged: number }[] = [];
    const patched = new Patched();
    const left = { bytes: 0, documents: 0 };
    const holds = new Map<string, { held: boolean; left: boolean }>();
    const taken: Taken[][] = [];
    for (const { unstarted, left: seated, framed, logged, room, ...asked } of Paged.decode(pages)) {
      const kind = ensureKind(asked.kind);
      const folding = new Folder(
        this.store,
        room === undefined ? undefined : { order: this.order, room },
      );
      const folded = await folding.run({ ...asked, kind }, unstarted === true ? null : undefined);
      if (room !== undefined) await this.rendered?.folded(asked, folding.taken, room);
      taken.push([...folding.taken]);
      const held = folding.held;
      const row = holds.get(asked.rowId) ?? { held: false, left: false };
      holds.set(asked.rowId, { held: row.held || held, left: row.left || !held });
      const told: Held =
        folded.kind === "folded" && folded.shown && folding.unmoved(seated)
          ? Folder.kept(folded)
          : folded;
      if (framed !== undefined)
        patched.add(
          {
            name: asked.name,
            kind,
            value: asked.value,
            entry: asked.entry,
            restored: seated !== undefined,
            framed,
          },
          told,
        );
      if (!held) {
        left.bytes += logged;
        left.documents += 1;
      }
      answers.push({ folded: told, held });
      rowed.push({ rowId: asked.rowId, logged });
    }
    // docs/spec/fields/merge.yaml, Cut; docs/spec/fields/log.yaml, Hold
    for (const [at, answer] of answers.entries()) {
      const row = rowed[at];
      if (row === undefined || !answer.held || holds.get(row.rowId)?.left !== true) continue;
      answer.held = false;
      left.bytes += row.logged;
      left.documents += 1;
    }
    const crossed = DocumentSize.refusal(patched.largest);
    if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
    return {
      answers,
      taken,
      reserve: {
        bytesWritten: patched.bytes + left.bytes,
        documentsWritten: patched.documents + left.documents,
      },
    };
  }
}
