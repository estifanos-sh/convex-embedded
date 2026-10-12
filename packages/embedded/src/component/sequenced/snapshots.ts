import type { Doc, QueryCtx } from "../server";
import { Capabilities } from "./capabilities";

/** The snapshot holds a device pages through (protocol §3.4), each under its own capability. */
export class Snapshots {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** The hold `hold` names, once its caller shows the capability `open` answered for it. */
  async held(args: {
    readonly hold: string;
    readonly identity?: string | undefined;
    readonly cap?: string | undefined;
  }): Promise<Doc<"snapshots"> | null> {
    const id = this.db.normalizeId("snapshots", args.hold);
    const hold = id === null ? null : await this.db.get(id);
    if (hold !== null)
      (await Capabilities.open(this.db)).check(args.identity, hold.field, hold.seq, args.cap);
    return hold;
  }
}
