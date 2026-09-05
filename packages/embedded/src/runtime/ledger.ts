import type { Validator } from "convex/values";

import { validateValue } from "./validate";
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
  readonly validator: Validator<Value, any, any>;
}

export interface LedgerReader {
  delete(request: { readonly id: string; readonly table: string }): Promise<void>;
  read<Value extends object>(request: LedgerRead<Value>): Promise<LedgerPage<Value>>;
}

export function createLedgerReader(
  store: RuntimeStorage,
  isAvailable: () => boolean,
  erase: (table: string, id: string) => Promise<void>,
  isDeviceTable: (table: string) => boolean,
): LedgerReader {
  return {
    async delete(request) {
      if (!isAvailable()) {
        throw new Error("ctx.ledger is available only while client.open(setup) is running.");
      }
      if (!request.table || !request.id) {
        throw new Error("ctx.ledger.delete requires a table name and record id.");
      }
      if (!isDeviceTable(request.table)) {
        throw new Error("ctx.ledger only permits device table records.");
      }
      await erase(request.table, request.id);
    },
    async read<Value extends object>(request: LedgerRead<Value>): Promise<LedgerPage<Value>> {
      if (!isAvailable()) {
        throw new Error("ctx.ledger is available only while client.open(setup) is running.");
      }
      if (!request.table) throw new Error("ctx.ledger.read requires a table name.");
      if (!isDeviceTable(request.table)) {
        throw new Error("ctx.ledger only permits device table records.");
      }
      const pageSize = request.pageSize ?? 256;
      if (!Number.isInteger(pageSize) || pageSize < 1 || pageSize > 512) {
        throw new RangeError("ctx.ledger.read pageSize must be an integer from 1 through 512.");
      }
      const page = await store.doc.page.read({
        cursor: request.cursor ?? undefined,
        order: "asc",
        pageSize,
        table: request.table,
      });
      return {
        cursor: page.cursor,
        docs: page.docs.map((doc) => decodeLedgerDoc(doc, request)),
      };
    },
  };
}

function decodeLedgerDoc<Value extends object>(
  doc: StoredDoc,
  request: LedgerRead<Value>,
): LedgerDoc<Value> {
  const { _creationTime, _id, ...value } = doc;
  validateValue(value, request.validator, `ledger ${request.table}:${_id}`);
  return { ...value, _creationTime, _id } as LedgerDoc<Value>;
}
