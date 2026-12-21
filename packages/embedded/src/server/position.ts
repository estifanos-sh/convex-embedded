import { Value } from "../client/value";
import type { Stand } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Stand} */
export class Position {
  constructor(readonly key: readonly unknown[]) {}

  /** {@link Stand} */
  static handed(cursor: string, stand: Position | undefined): string {
    return JSON.stringify(stand === undefined ? { e: cursor } : { k: stand.#key(), e: cursor });
  }

  #key(): unknown[] {
    return this.key.map((value) => (value === undefined ? [] : [Value.convexJson(value)]));
  }
}
