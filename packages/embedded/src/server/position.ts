import { Value } from "../client/value";

export class Position {
  constructor(readonly key: readonly unknown[]) {}

  static handed(cursor: string, stand: Position | undefined): string {
    return JSON.stringify(stand === undefined ? { e: cursor } : { k: stand.#key(), e: cursor });
  }

  #key(): unknown[] {
    return this.key.map((value) => (value === undefined ? [] : [Value.convexJson(value)]));
  }
}
