import type { Doc, Id, MutationCtx } from "../server";
import { type Claimed, Replicas } from "./replicas";
import type { Admission } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Runs } from "../../../../../docs/spec/mutations/replay.yaml";

/** {@link Admission}, {@link Runs} */
export class Admissions {
  #replicas: Replicas | undefined;
  #from = 0;
  #owed: { readonly id: Id<"admissions">; readonly held: Partial<Doc<"admissions">> } | undefined;

  constructor(private readonly ctx: MutationCtx) {}

  async next(claimed: Claimed): Promise<Replicas> {
    const following = this.#replicas?.next(claimed);
    if (following !== undefined) return (this.#replicas = following);
    await this.close();
    this.#from = claimed.envelope.mutationId + 1;
    return (this.#replicas = await Replicas.open(this.ctx, claimed, this));
  }

  get from(): number {
    return this.#from;
  }

  owe(row: Doc<"admissions">, held: Partial<Doc<"admissions">>): Doc<"admissions"> {
    this.#owed = { id: row._id, held: { ...this.#owed?.held, ...held } };
    return { ...row, ...held };
  }

  async close(): Promise<void> {
    const owed = this.#owed;
    this.#owed = undefined;
    if (owed !== undefined) await this.ctx.db.patch("admissions", owed.id, owed.held);
  }
}
