import type { Id, MutationCtx } from "../server";
import type { Admission } from "./answers";
import { Capabilities } from "./capabilities";
import { Receipts } from "./receipts";
import { type Claimed, Replicas } from "./replicas";
import { Secret } from "./secret";
import type { Admission as AdmissionLaw } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Held, Runs } from "../../../../../docs/spec/mutations/replay.yaml";

type Row = NonNullable<Admission>;

/** {@link AdmissionLaw}, {@link Runs}, {@link Held} */
export class Admissions {
  #replicas: Replicas | undefined;
  #from = 0;
  #owed: { readonly id: Id<"admissions">; readonly held: Partial<Row> } | undefined;
  #capabilities: Promise<Capabilities> | undefined;
  #receipts: Receipts | undefined;

  /** `held`: the admission row as the push call holds it before this component call's records. */
  constructor(
    private readonly ctx: MutationCtx,
    private readonly held: Admission | undefined,
  ) {}

  async next(claimed: Claimed): Promise<Replicas> {
    const following = this.#replicas?.next(claimed);
    if (following !== undefined) return (this.#replicas = following);
    await this.close();
    this.#from = claimed.envelope.mutationId + 1;
    return (this.#replicas = await Replicas.open(
      this.ctx,
      claimed,
      this,
      this.#replicas === undefined ? this.held : this.#replicas.admission,
    ));
  }

  get from(): number {
    return this.#from;
  }

  /** {@link Held}: the admission row as the last record opened leaves it. */
  get admission(): Admission {
    return this.#replicas === undefined ? (this.held ?? null) : this.#replicas.admission;
  }

  /** What a field's write is checked against: the secret, read at a call's first such check. */
  capabilities(): Promise<Capabilities> {
    this.#capabilities ??= Secret.find(this.ctx.db).then((secret) => new Capabilities(secret));
    return this.#capabilities;
  }

  /** The call's receipts of `writer`'s records, written at its close ({@link Receipts}). */
  receipts(writer: string): Receipts {
    this.#receipts ??= new Receipts(this.ctx.db, writer);
    return this.#receipts;
  }

  owe(row: Row, held: Partial<Row>): Row {
    this.#owed = { id: row._id, held: { ...this.#owed?.held, ...held } };
    return { ...row, ...held };
  }

  async close(): Promise<void> {
    const owed = this.#owed;
    this.#owed = undefined;
    if (owed !== undefined) await this.ctx.db.patch("admissions", owed.id, owed.held);
    await this.#receipts?.close();
  }
}
