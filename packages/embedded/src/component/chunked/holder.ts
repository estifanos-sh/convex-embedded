import { type Infer, type OptionalProperty, v, type Value, type VAny } from "convex/values";

import { inadmissible } from "../../lib/error";
import { DocumentSize } from "../../lib/size";
import { Paged } from "../../server/paged";
import type { Room } from "../room";
import { Folder, type Roomed, type Taken } from "./fold";
import { ensureKind, kindValidator } from "./kind";
import { framedValidator, Patched } from "./patched";
import type { Store } from "./store";
import { pairValidator, versionValidator } from "./version";
import type { Hold, Issued } from "../../../../../docs/spec/fields/log.yaml";
import type { Cut } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Hold}, {@link Issued} */
export const ownedValidator = () =>
  v.object({
    writer: v.string(),
    records: v.bytes(),
    /** {@link Issued} */
    sent: v.optional(v.array(v.object({ seed: v.string(), rows: v.bytes() }))),
    seed: v.optional(v.string()),
    pair: v.optional(pairValidator()),
    principal: v.optional(v.string()),
  });

export const fieldedValidator = () => ({
  field: v.string(),
  table: v.string(),
  rowId: v.string(),
  name: v.string(),
  kind: kindValidator(),
  value: v.any(),
  rest: v.number(),
  entry: v.optional(versionValidator()),
});

export const askedValidator = () => ({
  ...fieldedValidator(),
  own: v.optional(v.array(ownedValidator())),
  /** docs/spec/sync/peers.yaml, Folded */
  room: v.optional(v.string()),
});

/** {@link Hold} */
export const heldFieldValidator = () =>
  v.object({
    ...askedValidator(),
    unstarted: v.optional(v.literal(true)),
    named: v.optional(
      v.object({
        writer: v.string(),
        index: v.number(),
        folded: v.optional(v.number()),
        name: v.optional(v.id("chunkNames")),
        version: versionValidator(),
      }),
    ),
    read: v.optional(v.any()),
    digest: v.optional(v.string()),
    viewed: v.optional(v.number()),
    moved: v.optional(v.literal(true)),
    left: v.optional(v.string()),
    framed: v.optional(framedValidator()),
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
      shown: v.boolean(),
      entered: v.boolean(),
    }),
  );
export type Held = Infer<ReturnType<typeof heldValidator<"optional">>>;

export interface Folded {
  readonly answers: readonly { readonly folded: Held }[];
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

  async run(
    pages: readonly (readonly HeldField[])[],
    owed: Folded["reserve"] = { bytesWritten: 0, documentsWritten: 0 },
  ): Promise<Folded> {
    const answers: { folded: Held }[] = [];
    const patched = new Patched();
    let reserve: Folded["reserve"] = { bytesWritten: 0, documentsWritten: 0 };
    const taken: Taken[][] = [];
    const folders: Folder[] = [];
    for (const { unstarted, left: seated, framed, room, ...asked } of Paged.decode(pages)) {
      const kind = ensureKind(asked.kind);
      const folding = new Folder(
        this.store,
        room === undefined ? undefined : { order: this.order, room },
      );
      folders.push(folding);
      const folded = await folding.fold({ ...asked, kind }, unstarted === true ? null : undefined);
      if (room !== undefined) await this.rendered?.folded(asked, folding.taken, room);
      taken.push([...folding.taken]);
      const told: Held =
        folded.kind === "folded" && folded.shown && folding.unmoved(seated)
          ? Folder.kept(folded)
          : folded;
      if (framed !== undefined) {
        const patch = patched.add(
          {
            name: asked.name,
            kind,
            value: asked.value,
            entry: asked.entry,
            restored:
              seated !== undefined || (told.kind === "folded" && told.entered && !told.shown),
            framed,
          },
          told,
        );
        reserve = Holder.#plus(reserve, patch);
      }
      answers.push({ folded: told });
    }
    const crossed = DocumentSize.refusal(patched.largest);
    if (crossed !== undefined) throw inadmissible("limitExceeded", crossed);
    await Folder.close(folders, Holder.#plus(reserve, owed));
    return { answers, taken, reserve };
  }

  static #plus(this: void, a: Folded["reserve"], b: Folded["reserve"]): Folded["reserve"] {
    return {
      bytesWritten: a.bytesWritten + b.bytesWritten,
      documentsWritten: a.documentsWritten + b.documentsWritten,
    };
  }
}
