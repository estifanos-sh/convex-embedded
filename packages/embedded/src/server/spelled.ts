import { Value } from "../client/value";
import { record } from "../lib/record";
import type { Seal } from "../lib/seal";
import { Embedded } from "../schema/embedded";
import type { Brought, Text } from "./abreast";
import type { Answered, Listed } from "./answer";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Abreast, Lean } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Capability} */
export interface Sealed {
  readonly upTo: bigint;
  readonly identity: string | undefined;
  readonly seal: Seal;
}

/** {@link Lean}, {@link Abreast} */
export class Spelled {
  static encode(
    this: void,
    { changes, files, part }: Answered,
    seal: Sealed | undefined,
    texts: Brought | undefined,
  ): string {
    const { result, resultItems, resultKeys, resultRows, withheld } = part;
    const optional = (name: string, value: unknown): string =>
      value === undefined ? "" : `,"${name}":${Spelled.#json(value)}`;
    return [
      `{"changes":[${changes.map((change) => Spelled.#change(change, seal, texts?.get(change.row))).join()}]`,
      `,"files":${Spelled.#json([...files])}`,
      `,"result":${JSON.stringify(Spelled.#json(result))}`,
      optional("resultItems", resultItems),
      optional("resultKeys", resultKeys),
      optional("resultRows", resultRows),
      optional("upTo", seal?.upTo),
      optional("withheld", withheld),
      "}",
    ].join("");
  }

  static #change(
    this: void,
    change: Listed,
    seal: Sealed | undefined,
    texts: readonly Text[] | undefined,
  ): string {
    const { row } = change;
    const { table, rowId, embedded, merged } = row;
    if (change.kind === "alone")
      return Spelled.#json({
        print: change.print,
        rowId,
        table,
        ...(texts === undefined ? {} : { texts }),
      });
    const { units } = change;
    let out = "{";
    if (seal !== undefined && merged.length > 0) {
      const sealed = seal.seal.row(seal.identity, row);
      const caps = merged.map(
        ({ field, digest }) =>
          `{"field":${JSON.stringify(field)},"tag":"${sealed.tag(field, seal.upTo, digest)}"}`,
      );
      out += `"caps":[${caps.join()}],`;
    }
    if (embedded !== undefined) out += `"embedded":${Spelled.#json(embedded)},`;
    out += `"fields":${Spelled.#fields(row.fields)}`;
    const { lineage, refs } = Embedded.inline(row);
    if (lineage !== undefined) out += `,"lineage":${JSON.stringify(lineage)}`;
    if (refs !== undefined) out += `,"refs":${Spelled.#json(refs)}`;
    out += `,"rowId":${JSON.stringify(rowId)},"table":${JSON.stringify(table)}`;
    if (texts !== undefined) out += `,"texts":${Spelled.#json(texts)}`;
    if (units !== undefined) out += `,"units":${Spelled.#json(units)}`;
    return `${out}}`;
  }

  static #fields(this: void, row: unknown): string {
    const fields = record(row) ?? {};
    let out = "";
    for (const key of Object.keys(fields).sort()) {
      const value = fields[key];
      if (key === "_id" || value === undefined) continue;
      out += `${out === "" ? "" : ","}${JSON.stringify(key)}:${Spelled.#json(value)}`;
    }
    return `{${out}}`;
  }

  static #json(this: void, value: unknown): string {
    return JSON.stringify(
      typeof value === "string" || typeof value === "boolean" ? value : Value.convexJson(value),
    );
  }
}
