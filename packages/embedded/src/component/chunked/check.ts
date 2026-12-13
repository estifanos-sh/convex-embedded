/** {@link HeadLaw} */
import type {
  Applied,
  Behind,
  Born,
  Named,
  Reseeded,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Container } from "./container";
import { Field, PENDING } from "./field";
import { Own } from "./own";
import { Records, writerTie } from "./records";
import { Recorded } from "./recorded";
import { type Snap, Snapshot } from "./snapshot";
import type { Reads } from "./store";
import { FIRST } from "./version";
import type { Head as HeadLaw } from "../../../../../docs/spec/fields/merge.yaml";

export interface Asked {
  readonly field: string;
  readonly kind: Kind;
  readonly writer: string;
  readonly digest: string;
  readonly ops: readonly ArrayBuffer[];
  readonly whole?: boolean;
  /** {@link Behind} */
  readonly unstarted?: boolean;
  /** {@link Born} */
  readonly born?: boolean;
}

export class Check {
  constructor(private readonly reads: Reads) {}

  async writer(writer: string): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    await recorded.markers(writer);
    await recorded.admission(writer);
    await recorded.floor();
    return recorded.snap;
  }

  async read(asked: Asked): Promise<Snap> {
    const writer = await this.writer(asked.writer);
    return Snapshot.join(await this.field(asked), writer);
  }

  /** {@link Applied} {@link Behind} {@link Reseeded} */
  async field(asked: Asked): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    try {
      return await this.#field(asked, recorded);
    } catch (error) {
      if (!Container.unnamedError(error)) throw error;
      await recorded.own(asked.field, asked.writer);
      return recorded.snap;
    }
  }

  /** {@link Named} */
  async #field(asked: Asked, recorded: Recorded): Promise<Snap> {
    const field = await Field.open(recorded, asked.field, asked.kind, {
      kind: "digest",
      digest: asked.digest,
    });
    if (field === undefined) {
      if (asked.unstarted === true) return { ...recorded.snap, behind: true };
      const first = { version: FIRST, seed: asked.digest };
      recorded.kept =
        (await new Own(recorded).kept(asked.field, asked.writer, first)) !== undefined;
      if (!recorded.kept) await recorded.own(asked.field, asked.writer);
      return { ...recorded.snap, behind: true };
    }
    const named = await recorded.name(asked.field, asked.writer);
    if (asked.digest !== field.control.digest) {
      await recorded.own(asked.field, asked.writer);
      return recorded.snap;
    }
    const own = named?.index ?? PENDING;
    const tie = writerTie(asked.writer);
    if (asked.whole === true) {
      await field.all();
      for (const row of await recorded.own(asked.field, asked.writer))
        for (const record of Records.decode(row.records, row.writer).records)
          await field.need(Records.folded(record), own);
      for (const bytes of asked.ops) {
        const ops = Addressed.decode(new Uint8Array(bytes), tie);
        if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
        if ((await field.tied(ops, own, tie)).kind === "unnamed")
          return { ...recorded.snap, behind: true };
      }
      return recorded.snap;
    }
    const owned = new Own(recorded);
    const kept = await owned.kept(asked.field, asked.writer, field.control);
    recorded.kept = kept !== undefined;
    await owned.apply(field, asked.writer, own, kept);
    for (const bytes of asked.ops) {
      const ops = Addressed.decode(new Uint8Array(bytes), tie);
      if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
      await field.need(ops, own);
      if ((await field.tied(ops, own, tie)).kind === "unnamed")
        return { ...recorded.snap, behind: true };
      const judged = await field.judge(ops, own);
      if (!judged.held) await field.apply(ops, own, judged);
    }
    await field.present();
    return recorded.snap;
  }
}
