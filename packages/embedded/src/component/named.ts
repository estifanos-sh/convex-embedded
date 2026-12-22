import type {
  Appended,
  Keyring,
  Paged,
  Sealer,
  Staged,
} from "../../../../docs/spec/sync/keys.yaml";
import type { Doc, QueryCtx } from "./server";
import type { Stood } from "./standings";

/** {@link Sealer} */
export type Seat = "member" | "sealer";

/** {@link Staged} */
export type Removal = { readonly key: string; readonly run: number; readonly at: number };

/** {@link Staged} */
type Won = { readonly key: string; readonly run: number } | undefined;

/** {@link Keyring}, {@link Sealer}, {@link Staged}, {@link Paged} */
export class Named {
  readonly #named = new Map<string, Seat | undefined>();
  #run: { key: string; run: number } | undefined;
  /** {@link Staged} */
  #appended: number;
  /** {@link Staged} */
  readonly #won = new Map<number, Won>();
  /** {@link Paged} */
  readonly #held = new Map<string, Doc<"standings"> | null>();
  /** {@link Succeeded} */
  readonly #prior = new Map<string, { at: number; seat: Stood } | undefined>();

  constructor(
    private readonly ctx: QueryCtx,
    private readonly head: Doc<"keyrings">,
    private readonly fresh: boolean,
  ) {
    this.#appended = head.length - 1;
  }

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
    return await this.#seat(member, this.fresh ? null : await this.held(member));
  }

  async remove(member: string): Promise<Seat | undefined> {
    const seat = await this.seat(member);
    if (seat !== undefined) this.#named.set(member, undefined);
    return seat;
  }

  /** {@link Paged} */
  async held(member: string): Promise<Doc<"standings"> | null> {
    const cached = this.#held.get(member);
    if (cached !== undefined) return cached;
    const held = await this.ctx.db
      .query("standings")
      .withIndex("by_keyring_and_member", (q) =>
        q.eq("keyring", this.head._id).eq("member", member),
      )
      .unique();
    this.#held.set(member, held);
    return held;
  }

  /** {@link Paged} */
  hold(held: Doc<"standings">): void {
    this.#held.set(held.member, held);
  }

  /** {@link Paged} */
  forget(member: string): void {
    this.#held.delete(member);
  }

  /** {@link Appended} */
  async departed(member: string): Promise<number | undefined> {
    const held = await this.held(member);
    if (held === null) return undefined;
    const { appended } = held;
    const witnessed = appended.seat !== "removed" || appended.seated !== undefined;
    const removed = await this.removed(held);
    if (removed !== undefined) return witnessed ? removed.at : undefined;
    return appended.seat === "removed" && witnessed ? appended.at : undefined;
  }

  /** {@link Staged} */
  async *rows(from: number, end: number): AsyncGenerator<Doc<"entries">> {
    let at = from;
    for await (const row of this.#logged(from)) {
      const { after } = row;
      if (row.at > at && after !== undefined)
        yield* this.#staged(after.staged, after.run, at, Math.min(row.at, end));
      if (row.at >= end) return;
      yield row;
      at = row.at + 1;
    }
    const pending = this.#run;
    if (pending !== undefined && at < end) yield* this.#staged(pending.key, pending.run, at, end);
  }

  /** {@link Staged} */
  #logged(from: number) {
    return this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_at", (q) =>
        q.eq("keyring", this.head._id).eq("staged", undefined).gte("at", from),
      );
  }

  /** {@link Staged} */
  #staged(key: string, run: number, from: number, end: number) {
    return this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_staged_and_run", (q) =>
        q
          .eq("keyring", this.head._id)
          .eq("staged", key)
          .eq("run", run)
          .gte("at", from)
          .lt("at", end),
      );
  }

  /** {@link Staged} */
  async row(at: number): Promise<Doc<"entries"> | undefined> {
    for await (const row of this.rows(at, at + 1)) return row;
    return undefined;
  }

  /** {@link Staged} */
  appended(at: number): void {
    this.#appended = Math.max(this.#appended, at);
  }

  /** {@link Staged}, {@link Paged} */
  async standing(
    member: string,
    end = Number.POSITIVE_INFINITY,
  ): Promise<{ at: number; seat: Stood } | undefined> {
    return await this.#stood(member, await this.held(member), end);
  }

  async #stood(
    member: string,
    held: Doc<"standings"> | null,
    end = Number.POSITIVE_INFINITY,
  ): Promise<{ at: number; seat: Stood } | undefined> {
    if (held === null) return undefined;
    if (held.appended.at >= end) return await this.#before(member, end);
    const removed = await this.removed(held);
    return removed !== undefined && removed.at < end
      ? { at: removed.at, seat: "removed" }
      : held.appended;
  }

  /** {@link Staged} */
  async removed({ pending: removal }: Doc<"standings">): Promise<Removal | undefined> {
    if (removal === undefined) return undefined;
    const committed = this.#run;
    const won = removal.runs.some(({ key, run }) => key === committed?.key && run === committed.run)
      ? committed
      : this.#won.has(removal.from)
        ? this.#won.get(removal.from)
        : await this.#winner(removal.from);
    return removal.runs.find(({ key, run }) => key === won?.key && run === won.run);
  }

  /** {@link Paged} */
  async #before(member: string, end: number): Promise<{ at: number; seat: Stood } | undefined> {
    const key = `${member}\0${end}`;
    if (this.#prior.has(key)) return this.#prior.get(key);
    const prior = await this.#read(member, end);
    this.#prior.set(key, prior);
    return prior;
  }

  async #read(member: string, end: number): Promise<{ at: number; seat: Stood } | undefined> {
    const range = this.ctx.db.query("entries");
    const appended = await range
      .withIndex("by_keyring_and_member_and_staged_and_at", (q) =>
        q.eq("keyring", this.head._id).eq("member", member).eq("staged", undefined).lt("at", end),
      )
      .order("desc")
      .first();
    const joined = await range
      .withIndex("by_keyring_and_member_and_joined_and_at", (q) =>
        q
          .eq("keyring", this.head._id)
          .eq("member", member)
          .eq("joined", true)
          .gt("at", appended?.at ?? -1)
          .lt("at", end),
      )
      .order("desc")
      .first();
    if (joined !== null) return { at: joined.at, seat: "removed" };
    return appended === null ? undefined : { at: appended.at, seat: Named.seated(appended) };
  }

  /** {@link Staged} */
  async #winner(from: number): Promise<Won> {
    if (from > this.#appended) return undefined;
    const next = await this.#logged(from).first();
    if (next === null) return undefined;
    const won =
      next.at === from || next.after === undefined
        ? undefined
        : { key: next.after.staged, run: next.after.run };
    this.#won.set(from, won);
    return won;
  }

  /** {@link Paged} */
  static seated(this: void, row: { removed?: true; sealer?: true }): Stood {
    return row.removed === true ? "removed" : row.sealer === true ? "sealer" : "member";
  }

  async #seat(member: string, held: Doc<"standings"> | null): Promise<Seat | undefined> {
    const seat = this.fresh ? undefined : (await this.#stood(member, held))?.seat;
    const named = seat === "removed" ? undefined : seat;
    this.#named.set(member, named);
    return named;
  }
}
