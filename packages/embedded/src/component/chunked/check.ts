/** {@link HeadLaw} */
import type { Born, Hold, Named } from "../../../../../docs/spec/fields/log.yaml";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Container } from "./container";
import { Dictionary } from "./dictionary";
import { Field, PENDING } from "./field";
import { writerTie } from "./records";
import { Recorded } from "./recorded";
import type { Snap } from "./snapshot";
import type { Reads } from "./store";
import type { Head as HeadLaw } from "../../../../../docs/spec/fields/merge.yaml";

export interface Asked {
  readonly field: string;
  readonly kind: Kind;
  readonly writer: string;
  readonly digest: string;
  readonly ops: readonly ArrayBuffer[];
  readonly whole?: boolean;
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

  /** {@link Hold} */
  async field(asked: Asked): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    try {
      return await this.#field(asked, recorded);
    } catch (error) {
      if (!Container.unnamedError(error)) throw error;
      return recorded.snap;
    }
  }

  /** {@link Named} */
  async #field(asked: Asked, recorded: Recorded): Promise<Snap> {
    const field = await Field.open(recorded, asked.field, asked.kind, {
      kind: "digest",
      digest: asked.digest,
    });
    if (field === undefined) return recorded.snap;
    const named = await new Dictionary(recorded, asked.field, field.control).read(asked.writer);
    if (asked.digest !== field.control.digest) return recorded.snap;
    const own = named?.index ?? PENDING;
    const tie = writerTie(asked.writer);
    if (asked.whole === true) {
      await field.all();
      for (const bytes of asked.ops) {
        const ops = Addressed.decode(new Uint8Array(bytes), tie);
        if (!(await field.knows(ops, own))) return recorded.snap;
        if ((await field.tied(ops, own, tie)).kind === "unnamed") return recorded.snap;
      }
      return recorded.snap;
    }
    for (const bytes of asked.ops) {
      const ops = Addressed.decode(new Uint8Array(bytes), tie);
      if (!(await field.knows(ops, own))) return recorded.snap;
      await field.need(ops, own);
      if ((await field.tied(ops, own, tie)).kind === "unnamed") return recorded.snap;
      const judged = await field.judge(ops, own);
      if (!judged.held) await field.apply(ops, own, judged);
    }
    await field.present();
    return recorded.snap;
  }
}
