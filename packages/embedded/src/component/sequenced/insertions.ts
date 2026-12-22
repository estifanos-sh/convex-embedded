import { hostedError } from "../../lib/error";
import type { Writer } from "../../sequence/writer";
import type { MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { Taken } from "./taken";
import type { Filed } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Prefix } from "../../../../../docs/spec/fields/ids.yaml";

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

/** {@link Filed}; docs/spec/sync/retention.yaml, Lineage */
export class Insertions extends Lineage {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  async insert(
    minted: string,
    taken: string,
    filed: ReadonlySet<string>,
    counter: number,
    owner: string,
    writer: Writer,
    identity: string | undefined,
  ): Promise<void> {
    const ids = Taken.decode(taken);
    /** {@link Prefix} */
    const owned = new Map<string, boolean>([[writer.prefix, true]]);
    for (const [ordinal, lineage] of (minted.length === 0 ? [] : minted.split(",")).entries()) {
      const id = ids[ordinal];
      if (id === undefined || id === null || lineage.length === 0) continue;
      const parts = Insertions.minted(lineage);
      if (parts === undefined)
        throw claimRefused(`A replay's insert claims ${lineage}, no id minted for it.`);
      let owns = owned.get(parts.random);
      if (owns === undefined) {
        owns = await this.#owns(owner, identity, parts.random);
        owned.set(parts.random, owns);
      }
      if (!owns)
        throw claimRefused(`A replay claims an id under ${parts.random}, no prefix of its root.`);
      const { table, prefix } = parts;
      if ((await this.mint(table, prefix, parts.counter)) !== null)
        throw claimRefused(
          `A replay claims counter ${parts.counter} under ${prefix}, which names another row.`,
        );
      await this.db.insert("mints", { table, prefix, counter: parts.counter, rowId: id });
      if (filed.has(table))
        await this.db.insert("insertions", { table, rowId: id, owner, counter, ordinal, lineage });
    }
  }

  /** {@link Prefix} */
  async #owns(root: string, identity: string | undefined, prefix: string): Promise<boolean> {
    const row = await this.db
      .query("admissions")
      .withIndex("by_root_and_prefix", (q) => q.eq("root", root).eq("prefix", prefix))
      .first();
    return row !== null && row.identity === identity;
  }
}
