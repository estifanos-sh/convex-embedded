import type { OptionalProperty, Validator } from "convex/values";

import { validatorJson } from "../schema/meta";
import { validateJson } from "./validate";
import type { RuntimeStorage, StoredDoc } from "../storage/types";

export type LedgerDoc<Value extends object> = Readonly<
  Value & {
    _creationTime: number;
    _id: string;
  }
>;

export interface LedgerPage<Value extends object> {
  readonly cursor: string | null;
  readonly docs: readonly LedgerDoc<Value>[];
}

export interface LedgerRead<Value extends object> {
  readonly cursor?: string | null;
  readonly pageSize?: number;
  readonly table: string;
  readonly validator: Validator<Value, OptionalProperty, string>;
}

/** `ctx.ledger`: device table pages a setup action reads and erases while it runs. */
export class Ledger {
  constructor(
    private readonly store: RuntimeStorage,
    private readonly open: () => boolean,
    private readonly erase: (table: string, id: string) => Promise<void>,
    private readonly device: (table: string) => boolean,
  ) {}

  async delete(request: { readonly id: string; readonly table: string }): Promise<void> {
    this.admit(
      request.id ? request.table : "",
      "ctx.ledger.delete requires a table name and record id.",
    );
    await this.erase(request.table, request.id);
  }

  async read<Value extends object>(request: LedgerRead<Value>): Promise<LedgerPage<Value>> {
    this.admit(request.table, "ctx.ledger.read requires a table name.");
    const pageSize = request.pageSize ?? 256;
    if (!Number.isInteger(pageSize) || pageSize < 1 || pageSize > 512) {
      throw new RangeError("ctx.ledger.read pageSize must be an integer from 1 through 512.");
    }
    const page = await this.store.doc.page.read({
      cursor: request.cursor ?? undefined,
      order: "asc",
      pageSize,
      table: request.table,
    });
    return {
      cursor: page.cursor,
      docs: page.docs.map((doc) => decodeLedgerDoc(doc, request)),
    };
  }

  private admit(table: string, missing: string): void {
    if (!this.open()) {
      throw new Error("ctx.ledger is available only while client.open(setup) is running.");
    }
    if (!table) throw new Error(missing);
    if (!this.device(table)) throw new Error("ctx.ledger only permits device table records.");
  }
}

function decodeLedgerDoc<Value extends object>(
  doc: StoredDoc,
  request: LedgerRead<Value>,
): LedgerDoc<Value> {
  const { _creationTime, _id, ...value } = doc;
  validateJson(value, validatorJson(request.validator), `ledger ${request.table}:${_id}`);
  return { ...value, _creationTime, _id } as LedgerDoc<Value>;
}
