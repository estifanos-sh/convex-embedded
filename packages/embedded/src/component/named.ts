import type { Keyring, Paged, Sealer, Staged } from "../../../../docs/spec/sync/keys.yaml";
import type { Doc, Id, QueryCtx } from "./server";

/** {@link Sealer} */
export type Seat = "member" | "sealer";

/** {@link Keyring}, {@link Sealer}, {@link Staged}, {@link Paged} */
export class Named {
  readonly #named = new Map<string, Seat | undefined>();
  readonly #runs = new Map<string, number | undefined>();
  #run: { key: string; run: number } | undefined;

  constructor(
    private readonly ctx: QueryCtx,
    private readonly keyring: Id<"keyrings">,
    private readonly fresh: boolean,
  ) {}

  /** {@link Staged} */
  commit(key: string, run: number): void {
    this.#run = { key, run };
    this.#named.clear();
  }

  async add(member: string, seat: Seat = "member"): Promise<boolean> {
    if ((await this.seat(member)) === seat) return false;
    this.#named.set(member, seat);
    return true;
  }

  async holds(member: string): Promise<boolean> {
    return (await this.seat(member)) === "member";
  }

  async seat(member: string): Promise<Seat | undefined> {
    if (this.#named.has(member)) return this.#named.get(member);
    const named = await this.#newest(member);
    this.#named.set(member, named);
    return named;
  }

  async remove(member: string): Promise<Seat | undefined> {
    const seat = await this.seat(member);
    if (seat !== undefined) this.#named.set(member, undefined);
    return seat;
  }

  /** {@link Staged} */
  async logged(row: { staged?: string; run?: number }): Promise<boolean> {
    const { staged, run } = row;
    if (staged === undefined) return true;
    if (this.#run?.key === staged && this.#run.run === run) return true;
    if (!this.#runs.has(staged)) {
      const key = await this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_key", (q) => q.eq("keyring", this.keyring).eq("key", staged))
        .first();
      this.#runs.set(staged, key?.run);
    }
    const logged = this.#runs.get(staged);
    return logged !== undefined && logged === run;
  }

  /** {@link Staged} */
  async *rows(from: number, end: number): AsyncGenerator<Doc<"entries">> {
    let at = from;
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_at", (q) =>
        q.eq("keyring", this.keyring).eq("staged", undefined).gte("at", from),
      )) {
      const { after } = row;
      if (row.at > at && after !== undefined)
        yield* this.ctx.db
          .query("entries")
          .withIndex("by_keyring_and_staged_and_run", (q) =>
            q
              .eq("keyring", this.keyring)
              .eq("staged", after.staged)
              .eq("run", after.run)
              .gte("at", at)
              .lt("at", Math.min(row.at, end)),
          );
      if (row.at >= end) return;
      yield row;
      at = row.at + 1;
    }
  }

  /** {@link Staged} */
  async row(at: number): Promise<Doc<"entries"> | undefined> {
    for await (const row of this.rows(at, at + 1)) return row;
    return undefined;
  }

  async #newest(member: string): Promise<Seat | undefined> {
    if (this.fresh) return undefined;
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_member_and_at", (q) =>
        q.eq("keyring", this.keyring).eq("member", member),
      )
      .order("desc"))
      if (await this.logged(row))
        return row.removed === true ? undefined : row.sealer === true ? "sealer" : "member";
    return undefined;
  }
}
