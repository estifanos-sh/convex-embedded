import { ConvexError } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_PROTOCOL_MISMATCH } from "../contract/wire";
import type { Doc, QueryCtx } from "./server";
import type { Stood } from "./stamp";
import type {
  Current,
  Detected,
  Epoch,
  Kept,
  Pushed,
  Stamp as StampLaw,
} from "../../../../docs/spec/sync/reset.md";
import type { Priced, Sealed } from "../../../../docs/spec/sync/pages.yaml";

export const CLEARED = [
  "fieldControl",
  "rowControls",
  "fieldLive",
  "fieldRendered",
  "fieldRoots",
  "fieldLists",
  "fieldSeeds",
  "fieldSeeded",
  "fieldReached",
  "fieldKeys",
  "fieldIds",
  "fieldMoves",
  "fieldNodes",
  "fieldPages",
  "fieldLog",
  "chunkHeads",
  "chunkBodies",
  "chunkMaps",
  "chunkNames",
  "chunkRows",
  "chunkMarkers",
  "chunkHosted",
  "uploads",
  "passes",
] as const;

/** {@link StampLaw} */
export type Stance = "current" | "reset" | "stale";

/** {@link StampLaw}, {@link Priced} */
export class Contract {
  constructor(
    private readonly db: QueryCtx["db"],
    readonly row: Doc<"contracts"> | null,
  ) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Contract> {
    return new Contract(db, await db.query("contracts").first());
  }

  /** {@link Current} */
  async stance(): Promise<Stance> {
    if (this.row?.status.kind === "reset") return "reset";
    if (Contract.current(this.row)) return "current";
    return (await Contract.empty(this.db, this.row)) ? "current" : "stale";
  }

  /** {@link Detected}, {@link Epoch}, {@link Pushed} */
  static current(this: void, row: Stood): boolean {
    return row?.wire === CURRENT_WIRE_CONTRACT_ID && row.status.kind === "begun";
  }

  /** {@link Kept} */
  static async empty(
    this: void,
    db: QueryCtx["db"],
    row: Doc<"contracts"> | null,
  ): Promise<boolean> {
    for (const table of CLEARED) if ((await db.query(table).first()) !== null) return false;
    return row === null || (await db.query("keyrings").first()) === null;
  }

  /** {@link Sealed} */
  static unsealed(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message:
        "The deployment holds no secret to seal a page's span under until a device's reset makes it.",
    });
  }
}
