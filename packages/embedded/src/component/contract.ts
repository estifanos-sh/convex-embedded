import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { first } from "./first";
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
import type { Priced } from "../../../../docs/spec/sync/pages.yaml";

export const CLEARED = [
  "chunkHeads",
  "chunkBodies",
  "chunkMaps",
  "chunkNames",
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
    return new Contract(db, await first(db.query("contracts")));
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
}
