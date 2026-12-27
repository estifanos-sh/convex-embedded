/** {@link Ranged} */
import type { GenericDocument } from "convex/server";

import type { Version } from "../component/chunked/version";
import { DocumentSize } from "../lib/size";
import { EMBEDDED, Embedded } from "../schema/embedded";
import type { Ranged } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const ENTRY: Version = { counter: 0, nonce: "0".repeat(16) };

/** {@link Ranged}; docs/spec/principles.yaml, Cost */
export class Rest {
  #sized: { readonly whole: number; readonly versions: Record<string, unknown> } | undefined;

  constructor(private readonly row: GenericDocument | null) {}

  /** {@link Ranged} */
  of(name: string): number {
    const { row } = this;
    if (row === null) return 0;
    const { whole, versions } = (this.#sized ??= Rest.#measured(row));
    const held = (from: Record<string, unknown>) =>
      Object.hasOwn(from, name) ? DocumentSize.entry(name, from[name]) : 0;
    return (
      whole -
      held(row) -
      held(versions) +
      DocumentSize.entry(name, "") +
      DocumentSize.entry(name, ENTRY)
    );
  }

  static #measured(this: void, row: GenericDocument) {
    const embedded = Embedded.decode(row);
    let whole = DocumentSize.value({
      ...row,
      [EMBEDDED]: { versions: {}, ...embedded.with({}).value },
    });
    for (const [name, entry] of Object.entries(embedded.versions))
      whole += DocumentSize.entry(name, entry);
    return { whole, versions: embedded.versions };
  }
}
