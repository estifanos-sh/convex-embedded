import { EmbeddedInvariantError, inadmissible } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { Named, Removal } from "./named";
import type { Doc, Id, MutationCtx } from "./server";
import type { Paged, Staged } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Paged} */
export type Stood = Doc<"standings">["appended"]["seat"];

/** {@link Paged} */
const SHARE = LIMITS.bytesRead / LIMITS.indexRanges;

/** {@link Paged}, {@link Staged} */
export class Standings {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Paged} */
  async append(
    named: Named,
    keyring: Id<"keyrings">,
    member: string,
    at: number,
    seat: Stood,
  ): Promise<void> {
    const held = await named.held(member);
    const seated =
      held === null
        ? undefined
        : held.appended.seat === "removed"
          ? held.appended.seated
          : held.appended.at;
    const appended =
      seat === "removed" ? { at, seat, ...(seated === undefined ? {} : { seated }) } : { at, seat };
    if (held === null) {
      await this.ctx.db.insert("standings", { keyring, member, appended });
      named.forget(member);
      return;
    }
    const removed = await named.removed(held);
    if (removed !== undefined) {
      const row = await this.ctx.db
        .query("entries")
        .withIndex("by_keyring_and_staged_and_run", (q) =>
          q
            .eq("keyring", keyring)
            .eq("staged", removed.key)
            .eq("run", removed.run)
            .eq("at", removed.at),
        )
        .unique();
      if (row === null)
        throw new EmbeddedInvariantError(`a joined \`Remove\` of ${member} the log does not hold`);
      await this.ctx.db.patch("entries", row._id, { joined: true });
    }
    const standing = { keyring, member, appended };
    await this.ctx.db.replace("standings", held._id, standing);
    named.hold({ ...standing, _id: held._id, _creationTime: held._creationTime });
  }

  /** {@link Staged}, {@link Paged} */
  async stage(named: Named, member: string, from: number, removal: Removal): Promise<void> {
    const held = await named.held(member);
    if (held === null)
      throw new EmbeddedInvariantError(`a staged \`Remove\` of ${member}, whom no standing names`);
    const { pending } = held;
    const runs =
      pending?.from === from ? pending.runs.filter(({ key }) => key !== removal.key) : [];
    const standing = {
      keyring: held.keyring,
      member,
      appended: held.appended,
      pending: { from, runs: [...runs, removal] },
    };
    if (DocumentSize.measure(standing, LIMITS.longestId) > SHARE)
      throw inadmissible(
        "limitExceeded",
        `a staged \`Remove\` of ${member} past the ${SHARE} bytes its standing holds`,
      );
    await this.ctx.db.replace("standings", held._id, standing);
    named.hold({ ...standing, _id: held._id, _creationTime: held._creationTime });
  }

  /** {@link Staged} */
  async prune(row: Doc<"entries">): Promise<void> {
    const { keyring, member, staged: key, run, at } = row;
    if (member === undefined || key === undefined) return;
    const held = await this.#held(keyring, member);
    const pending = held?.pending;
    if (held === null || pending === undefined) return;
    const runs = pending.runs.filter(
      (removal) => removal.key !== key || removal.run !== run || removal.at !== at,
    );
    if (runs.length !== pending.runs.length)
      await this.ctx.db.patch("standings", held._id, { pending: { ...pending, runs } });
  }

  async #held(keyring: Id<"keyrings">, member: string): Promise<Doc<"standings"> | null> {
    return await this.ctx.db
      .query("standings")
      .withIndex("by_keyring_and_member", (q) => q.eq("keyring", keyring).eq("member", member))
      .unique();
  }
}
