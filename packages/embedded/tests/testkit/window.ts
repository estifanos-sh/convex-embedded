import { handle } from "../../src/runtime/handle";
import { forged } from "./value";

/** The raw store window the devtools panel pages and edits. */
export interface StoreWindow {
  rows(
    table: string,
    cursor: string | null,
  ): Promise<{ rows: Record<string, unknown>[]; cursor: string | null }>;
}

/**
 * The store window of a client built from any copy of the package: the handle key is a registered
 * symbol, so a client from `dist` answers it as one built from source does.
 */
export function storeWindow(client: object): StoreWindow {
  return forged<{ store: StoreWindow }>(Reflect.get(client, handle)).store;
}
