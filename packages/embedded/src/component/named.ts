import type { Keyring, Paged, Sealer, Staged } from "../../../../docs/spec/sync/keys.yaml";
import type { Id, QueryCtx } from "./server";

/** What an audience's log names an account: a member, or a sealer, which reads none of it. */
export type Seat = "member" | "sealer";

/**
 * Which members an audience's log names: a member is named while the newest entry of the log
 * about it, its `Root`, an `Add` or a `Remove`, adds it, so every `Add` of a member counts toward
 * {@link Keyring} and a `Remove` takes back exactly what it counted; an `Add` tagged `sealer` seats
 * a sealer, counted toward nothing ({@link Sealer}). A `Remove` staged ahead of its `Key` is the
 * log's only once that `Key` names its run, or within the call that commits or files that run
 * ({@link Staged}). Each member is one indexed read of its newest entries, once a call, then kept
 * as the call moves it, so a call costs one range for each member it touches, whatever the
 * audience's size ({@link Paged}).
 */
export class Named {
  readonly #named = new Map<string, Seat | undefined>();
  readonly #runs = new Map<string, number | undefined>();
  #run: { key: string; run: number } | undefined;

  constructor(
    private readonly ctx: QueryCtx,
    private readonly keyring: Id<"keyrings">,
    private readonly fresh: boolean,
  ) {}

  /** The run `run` of the staging of `key`, which this call commits or files, counts as logged. */
  commit(key: string, run: number): void {
    this.#run = { key, run };
    this.#named.clear();
  }

  /** An `Add` or `Root` of `member` in `seat`: whether it names one more there. */
  async add(member: string, seat: Seat = "member"): Promise<boolean> {
    if ((await this.seat(member)) === seat) return false;
    this.#named.set(member, seat);
    return true;
  }

  /** Whether the log names `member` a member. */
  async holds(member: string): Promise<boolean> {
    return (await this.seat(member)) === "member";
  }

  /** The seat the log names `member` in, if any. */
  async seat(member: string): Promise<Seat | undefined> {
    if (this.#named.has(member)) return this.#named.get(member);
    const named = await this.#newest(member);
    this.#named.set(member, named);
    return named;
  }

  /** A `Remove` of `member`: the seat the log named it in. */
  async remove(member: string): Promise<Seat | undefined> {
    const seat = await this.seat(member);
    if (seat !== undefined) this.#named.set(member, undefined);
    return seat;
  }

  /** Whether an entry row is the log's: one appended, or of a staged run its `Key` names. */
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
