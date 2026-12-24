import { Value } from "../client/value";
import type { Handed } from "./returned";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Installed } from "../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const KEYS = Object.keys;
const OWN = Object.hasOwn;
const CREATE = Object.create;

/** {@link Unreturned} */
interface Candidate<R> {
  readonly row: R;
  readonly fields: Record<string, unknown>;
  readonly keys: readonly string[];
  added: boolean;
}

/** {@link Unreturned} */
export class Matched<R extends Handed> {
  readonly #documents: Record<string, Candidate<R>> = CREATE(null);
  readonly #revisions: Record<string, Candidate<R>> = CREATE(null);
  readonly #files: Record<string, Candidate<R>> = CREATE(null);
  readonly #returned: R[] = [];

  constructor(rows: readonly R[]) {
    for (let at = 0; at < rows.length; at += 1) {
      const row = rows[at];
      if (row?.fields === undefined) continue;
      const named = OWN(row.fields, "_id")
        ? this.#documents
        : OWN(row.fields, "revId")
          ? this.#revisions
          : this.#files;
      named[row.name] = { row, fields: row.fields, keys: KEYS(row.fields), added: false };
    }
  }

  get rows(): readonly R[] {
    return this.#returned;
  }

  /** {@link Unreturned} */
  visit(held: Record<string, unknown>): void {
    this.#match(held, this.#documents, OWN(held, "_id") ? held._id : undefined);
    this.#match(held, this.#revisions, OWN(held, "revId") ? held.revId : undefined);
    this.#match(held, this.#files, OWN(held, "storageId") ? held.storageId : undefined);
  }

  #match(held: Record<string, unknown>, named: Record<string, Candidate<R>>, name: unknown): void {
    const candidate = typeof name === "string" ? named[name] : undefined;
    if (candidate === undefined || candidate.added) return;
    for (let at = 0; at < candidate.keys.length; at += 1) {
      const key = candidate.keys[at];
      if (key !== undefined && (!OWN(held, key) || !Value.equal(held[key], candidate.fields[key])))
        return;
    }
    candidate.added = true;
    this.#returned[this.#returned.length] = candidate.row;
  }
}
