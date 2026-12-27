import { type Infer, v } from "convex/values";

import {
  type AskedAnswer,
  type Asked,
  countedValidator,
  type Landed,
  statedValidator,
  unspentValidator,
} from "../lib/write";
import { Admission } from "./admission";
import { Carrier, stoodValidator } from "./carrier";
import { Keyrings, appendValidator } from "./keyring";
import { Room } from "./room";
import { Paged } from "../server/paged";
import { type Answered, callerValidator, epochValidator, unstarted } from "./sequenced/answers";
import { Replicas } from "./sequenced/replicas";
import type { MutationCtx } from "./server";
import { Told } from "./told";
import type { Asked as AskedLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";

/** {@link AskedLaw} */
export const inquiredValidator = () =>
  v.object({
    standing: statedValidator(),
    caller: callerValidator(),
    epoch: epochValidator(),
    asked: v.array(countedValidator()),
    retired: v.optional(v.array(v.string())),
    refused: v.optional(v.array(unspentValidator())),
    replayed: v.optional(v.literal(true)),
    /** {@link Borne} */
    roots: v.optional(v.array(appendValidator())),
    stood: v.optional(v.array(stoodValidator())),
  });
export type Inquired = Infer<ReturnType<typeof inquiredValidator>>;

/** {@link AskedLaw}, {@link Refused} */
export class Inquiry {
  readonly #answers: AskedAnswer[] = [];
  readonly #landed: Landed[] = [];

  #inserts: string | undefined;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly inquired: Inquired,
  ) {}

  async run(): Promise<Asked> {
    const { ctx, inquired } = this;
    const admission = await Admission.open(ctx, inquired);
    if (admission === undefined) return { answers: [], unbound: true };
    const { admissions, writer, root, identity } = admission;
    const sealed = await admission.retire(inquired.retired ?? []);
    if (inquired.asked.length > 0) {
      const { bound, answers } = await Replicas.admit(ctx, {
        writer: writer.hex,
        caller: { kind: "read", identity },
        root,
        epoch: inquired.epoch,
        records: inquired.asked,
      });
      if (!bound) return { answers: [], unbound: true };
      for (const answered of answers) this.#answer(answered);
    }
    const room = new Room(ctx);
    for (const { counter, seed, error, claims = [] } of inquired.refused ?? []) {
      /** {@link Gap} */
      const gap =
        inquired.replayed === true && inquired.asked.length === 0 ? { gap: true as const } : {};
      const replicas = await admissions.next(
        admission.claimed({ seed, counter, minted: 0, ...gap }),
      );
      const told = replicas.answer(replicas.exact === undefined ? "pushed" : "asked");
      if (told !== undefined) {
        if (told.outcome === "unbound") return { answers: [], unbound: true };
        this.#answer(told);
        continue;
      }
      // docs/spec/sync/push.yaml, Refused
      const outcome = error.code === "EMBEDDED_REJECTED" ? "rejected" : "limitExceeded";
      await replicas.settle(outcome, undefined, error);
      await room.release(writer.hex, counter);
      await room.pass(writer.hex, claims);
      this.#answers.push({
        kind: "resent",
        at: ctx.meta.getSnapshotTs(),
        receipt: { kind: "refused", error },
        readyThrough: counter,
      });
    }
    await this.#rooted();
    admission.stamp();
    await admissions.file();
    await admissions.close();
    const seat = admissions.id;
    return {
      answers: this.#answers,
      ...(sealed.length === 0 ? {} : { sealed }),
      ...(seat === undefined ? {} : { seat }),
      ...(this.#landed.length === 0 ? {} : { chunks: Paged.encode(this.#landed) }),
    };
  }

  #answer(answered: Answered): void {
    const told = Told.decode(answered);
    switch (told.kind) {
      case "resent":
      case "acked":
      case "behind":
      case "taken":
      case "reclaimed": {
        this.#answers.push(told);
        this.#landed.push(...Paged.decode(answered.bare ?? []).map(unstarted));
        const inserts = answered.effects?.inserts;
        if (answered.error === undefined && told.kind === "resent")
          this.#inserts = [this.#inserts, inserts].filter(Boolean).join(",");
        return;
      }
      default:
        return;
    }
  }

  /** {@link Borne} */
  async #rooted(): Promise<void> {
    const { roots, stood = [] } = this.inquired;
    if (roots === undefined) return;
    const keyrings = new Keyrings(this.ctx);
    const decided = await new Carrier(roots, stood).decide(keyrings, this.#inserts);
    if (decided.kind === "denied") return;
    for (const call of decided.calls) await keyrings.append(this.ctx, call, decided);
  }
}
