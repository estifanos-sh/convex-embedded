import type {
  GenericDataModel,
  GenericDatabaseWriter,
  GenericDocument,
  GenericMutationCtx,
} from "convex/server";
import type { Value } from "convex/values";

import { compare } from "../lib/compare";
import { limited } from "../lib/error";
import { Rows } from "../lib/rows";
import type { Refused } from "../../../../docs/spec/sync/push.yaml";

type Patch = Record<string, Value | undefined>;

/** {@link Refused} */
export class Overlay {
  readonly #patches = new Rows<Patch>();
  #flushed = 0;
  #written = 0;
  #torn = false;

  constructor(
    private readonly meta: Pick<
      GenericMutationCtx<GenericDataModel>["meta"],
      "getTransactionMetrics"
    >,
  ) {}

  get stands(): boolean {
    return this.#patches.size > 0;
  }

  /** {@link Refused} */
  get flushed(): number {
    return this.#flushed;
  }

  /** {@link Refused} */
  get written(): number {
    return this.#written;
  }

  get torn(): boolean {
    return this.#torn;
  }

  add(table: string, id: string, patch: Patch): void {
    this.#patches.set(table, id, { ...this.#patches.get(table, id), ...patch });
  }

  over(table: string, id: string, row: GenericDocument): GenericDocument {
    const patch = this.#patches.get(table, id);
    return patch === undefined ? row : Overlay.patched(row, patch);
  }

  static patched(this: void, row: GenericDocument, patch: Patch): GenericDocument {
    const out: GenericDocument = { ...row };
    let added = false;
    for (const [name, value] of Object.entries(patch))
      if (value === undefined) delete out[name];
      else {
        added ||= !Object.hasOwn(out, name);
        out[name] = value;
      }
    return added ? Object.fromEntries(Object.entries(out).sort(([a], [b]) => compare(a, b))) : out;
  }

  async flush(
    writes: Pick<GenericDatabaseWriter<GenericDataModel>, "patch" | "normalizeId">,
  ): Promise<void> {
    if (!this.stands) return;
    const before = await this.#used();
    for (const [table, row, patch] of this.#patches.entries()) {
      const id = writes.normalizeId(table, row);
      if (id !== null) {
        await writes.patch(table, id, patch).catch((error: unknown) => {
          this.#torn = true;
          throw limited(error);
        });
        this.#flushed += 1;
      }
      this.#patches.delete(table, row);
    }
    this.#written += (await this.#used()) - before;
  }

  async #used(): Promise<number> {
    return (await this.meta.getTransactionMetrics()).documentsWritten.used;
  }
}
