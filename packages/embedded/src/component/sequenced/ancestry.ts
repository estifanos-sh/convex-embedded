import { Writer } from "../../sequence/id";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import type { Bound } from "../../../../../docs/spec/mutations/admission.yaml";

/**
 * The writers a replica's root pushed as ({@link Bound}): each filed under the root its first
 * admitted push named, beside the one it succeeded, never changed after.
 */
export class Ancestry {
  constructor(private readonly db: MutationCtx["db"]) {}

  /**
   * File `writer` under `root` on its first admitted push, beside the writer the root last pushed
   * as, which it succeeds.
   */
  async file(root: string, writer: Writer): Promise<void> {
    const held = await this.db
      .query("ancestry")
      .withIndex("by_hex", (q) => q.eq("hex", writer.hex))
      .unique();
    if (held !== null) return;
    const last = await this.db
      .query("ancestry")
      .withIndex("by_root", (q) => q.eq("root", root))
      .order("desc")
      .first();
    await this.db.insert("ancestry", {
      root,
      writer: Bytes.buffer(writer.bytes),
      hex: writer.hex,
      ...(last === null ? {} : { prior: last.writer }),
    });
  }
}
