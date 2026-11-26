import type { Keyring, Paged, Staged } from "../../../../docs/spec/sync/keys.yaml";
import type { Id, QueryCtx } from "./server";

/**
 * Which members an audience's log names: a member is named while the newest entry of the log
 * about it, its `Root`, an `Add` or a `Remove`, adds it, so every `Add` counts toward
 * {@link Keyring} and a `Remove` takes back exactly what it counted. A `Remove` staged ahead of
 * its `Key` is the log's only once that `Key` names its run, or within the call that commits or
 * files that run ({@link Staged}). Each member is one indexed read of its newest entries, once a
 * call, then kept as the call moves it, so a call costs one range for each member it touches,
 * whatever the audience's size ({@link Paged}).
 */
export class Named {
  readonly #named = new Map<string, boolean>();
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

  /** An `Add` or `Root` of `member`: whether it names one more. */
  async add(member: string): Promise<boolean> {
    if (await this.holds(member)) return false;
    this.#named.set(member, true);
    return true;
  }

  /** Whether the log names `member`. */
  async holds(member: string): Promise<boolean> {
    const held = this.#named.get(member);
    if (held !== undefined) return held;
    const named = await this.#newest(member);
    this.#named.set(member, named);
    return named;
  }

  /** A `Remove` of `member`: whether the log named it. */
  async remove(member: string): Promise<boolean> {
    if (!(await this.holds(member))) return false;
    this.#named.set(member, false);
    return true;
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

  async #newest(member: string): Promise<boolean> {
    if (this.fresh) return false;
    for await (const row of this.ctx.db
      .query("entries")
      .withIndex("by_keyring_and_member_and_at", (q) =>
        q.eq("keyring", this.keyring).eq("member", member),
      )
      .order("desc"))
      if (await this.logged(row)) return row.removed !== true;
    return false;
  }
}
