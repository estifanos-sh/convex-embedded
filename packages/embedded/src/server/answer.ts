import { v, type GenericId, type Infer, type Value as ConvexValue } from "convex/values";
import type {
  DocumentByName,
  GenericDataModel,
  GenericQueryCtx,
  SystemDataModel,
} from "convex/server";

import { Value } from "../client/value";
import { unbase64 } from "../lib/base64";
import { Hex } from "../lib/digest";
import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { Prints } from "../lib/prints";
import { record } from "../lib/record";
import type { Bounded } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import { refusal } from "../runtime/context/values";
import { Embedded, inlineFields } from "../schema/embedded";
import { fieldValue } from "../schema/field";
import { pointerPart } from "../schema/id";
import { Rows as Keyed } from "../lib/rows";
import type { Installation } from "./installation";
import { Position } from "./position";
import { Intact } from "./intact";
import type { Walked } from "./walked";
import { type Minted, type QueryRow, type Ranged, rangedValidator } from "./query";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Scope, Snapshot } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Fingerprint,
  Known,
  Lean,
  Projected,
  Reduced,
  Stand,
  Unreturned,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Digest } from "../../../../docs/spec/files/storage.yaml";
import type { Rows, Union } from "../../../../docs/spec/files/hosted.yaml";
import type { Stated } from "../../../../docs/spec/fields/sealed.yaml";

const pageFileValidator = () =>
  v.object({
    storageId: v.string(),
    file: v.union(
      v.null(),
      v.object({
        sha256: v.string(),
        size: v.number(),
        contentType: v.optional(v.string()),
        creationTime: v.number(),
        url: v.string(),
        sealed: v.boolean(),
      }),
    ),
  });

type PageFile = Infer<ReturnType<typeof pageFileValidator>>;

/** {@link Lean} */
const changedFields = () => ({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  embedded: v.optional(v.any()),
  ...inlineFields(),
  files: v.optional(v.array(v.string())),
  /** {@link Snapshot} */
  units: v.optional(v.bytes()),
});

/** {@link Known} */
const knownValidator = () => v.object({ table: v.string(), rowId: v.string(), print: v.bytes() });

/** {@link Lean}, {@link Capability}, {@link Known} */
const pageChangeValidator = () =>
  v.union(
    v.object({
      ...changedFields(),
      caps: v.optional(v.array(v.object({ field: v.string(), tag: v.string() }))),
    }),
    knownValidator(),
  );

/** {@link Lean}, {@link Capability} */
export const pageRowsValidator = () =>
  v.object({
    changes: v.array(pageChangeValidator()),
    files: v.array(pageFileValidator()),
    upTo: v.optional(v.int64()),
  });

export const resultPartValidator = () =>
  v.object({
    result: v.any(),
    /** {@link Lean} */
    resultRows: v.optional(
      v.array(
        v.object({
          path: v.string(),
          table: v.string(),
          rowId: v.string(),
          keys: v.optional(v.array(v.string())),
        }),
      ),
    ),
    /** {@link Lean} */
    resultKeys: v.optional(v.array(v.string())),
    /** {@link Unreturned} */
    withheld: v.optional(rangedValidator()),
    /** {@link Lean} */
    resultItems: v.optional(v.number()),
  });

/** {@link Scope} */
const scopedValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** {@link Reduced} */
export const askValidator = () =>
  v.object({
    /** {@link Scope} */
    scoped: v.optional(v.array(scopedValidator())),
    /** {@link Known} */
    known: v.optional(v.bytes()),
  });
export type Ask = Infer<ReturnType<typeof askValidator>>;

/** {@link Lean}, {@link Known} */
export type Listed =
  | {
      readonly kind: "whole";
      readonly row: QueryRow;
      readonly files: string[];
      readonly units: ArrayBuffer | undefined;
    }
  | {
      readonly kind: "alone";
      readonly row: QueryRow;
      readonly files: string[];
      readonly print: ArrayBuffer;
    };

/** {@link Reduced}, {@link Tail} */
export type Answered = {
  readonly changes: readonly Listed[];
  readonly files: readonly PageFile[];
  readonly part: Infer<ReturnType<typeof resultPartValidator>>;
};

type StoredFile = {
  storageId: GenericId<"_storage">;
  document: DocumentByName<SystemDataModel, "_storage">;
};

type Reader = Pick<GenericQueryCtx<GenericDataModel>, "db" | "storage" | "meta" | "runQuery">;

/** {@link Reduced}, {@link Fingerprint}, {@link Lean} */
export class Answer {
  constructor(
    private readonly ctx: Reader,
    private readonly installation: Installation,
  ) {}

  /** {@link Unreturned} */
  async read(
    { value, suspect }: Walked,
    rows: readonly QueryRow[],
    withheld: Ranged | undefined,
    minted: readonly Minted[],
    ask: Ask,
  ): Promise<Answered> {
    if (suspect !== undefined) {
      const refused = refusal(suspect.value);
      if (refused !== undefined) throw refused;
      /** {@link Grown}, {@link Bounded} */
      const crossed = Limit.crossed(suspect.value);
      if (crossed !== undefined) {
        const { name } = await this.ctx.meta.getFunctionMetadata();
        throw inadmissible("limitExceeded", Limit.returned(name, crossed));
      }
    }
    const stored = new Map<string, StoredFile | null>();
    const sent: Extract<Listed, { kind: "whole" }>[] = [];
    const scoped = new Keyed<true>();
    for (const { table, rowId } of ask.scoped ?? []) scoped.set(table, rowId, true);
    const placed = resultPart(value, rows, withheld, minted);
    const part = Answer.#part(value, rows, placed);
    for (const row of rows)
      sent.push({
        kind: "whole",
        row,
        files: await this.#stored(row, stored),
        units: this.#units(row, scoped),
      });
    const known = Answer.#known(ask.known);
    const files = await this.#files(sent, stored);
    if (known.size === 0) return { changes: sent, files, part };
    const sha = new Map(files.map(({ storageId, file }) => [storageId, file?.sha256 ?? null]));
    const prints = new Prints();
    const changes = sent.map((held): Listed => {
      const { table, rowId, fields, embedded } = held.row;
      const print = prints.member(
        table,
        rowId,
        prints.plain(embedded === undefined ? fields : { ...record(fields), embedded }),
        [],
        held.files.map((id): [string, string | null] => [id, sha.get(id) ?? null]),
        held.units,
        Embedded.inline(held.row),
      );
      return known.has(Hex.encode(print))
        ? { kind: "alone", row: held.row, files: held.files, print: new Uint8Array(print).buffer }
        : held;
    });
    const whole = new Set(changes.flatMap((each) => (each.kind === "alone" ? [] : each.files)));
    return { changes, files: files.filter(({ storageId }) => whole.has(storageId)), part };
  }

  /** {@link Known} */
  static #known(this: void, known: ArrayBuffer | undefined): Set<string> {
    const bytes = new Uint8Array(known ?? new ArrayBuffer(0));
    const held = new Set<string>();
    for (let at = 0; at + 8 <= bytes.length; at += 8)
      held.add(Hex.encode(bytes.subarray(at, at + 8)));
    return held;
  }

  /** {@link Snapshot}, {@link Scope} */
  #units({ table, rowId, units }: QueryRow, scoped: Keyed<true>): ArrayBuffer | undefined {
    return units === undefined || (!this.installation.roomed(table) && !scoped.has(table, rowId))
      ? undefined
      : units;
  }

  /** {@link Union} */
  async #stored(row: QueryRow, stored: Map<string, StoredFile | null>): Promise<string[]> {
    const ids = new Set<string>();
    for (const reference of this.installation.filed.get(row.table)?.references(row.fields) ?? [])
      ids.add(reference.id);
    const files = [];
    for (const id of [...ids].sort()) {
      const storageId = this.ctx.db.system.normalizeId("_storage", id);
      if (storageId === null) continue;
      if (!stored.has(id)) {
        const document = await this.ctx.db.system.get("_storage", storageId);
        stored.set(id, document === null ? null : { storageId, document });
      }
      files.push(id);
    }
    return files;
  }

  /** {@link Lean} */
  static #part(this: void, value: unknown, rows: readonly QueryRow[], part: Part) {
    const { resultRows, ...rest } = part;
    const path = Array.isArray(value) ? "/" : "/page/";
    const placed = new Map(resultRows.map((row) => [row.path, row]));
    const keys = placed.get(`${path}0`)?.keys;

    let items = 0;
    for (; items < rows.length; items += 1) {
      const row = placed.get(`${path}${items}`);
      if (
        row === undefined ||
        rows[items]?.table !== row.table ||
        rows[items]?.rowId !== row.rowId ||
        row.keys?.length !== keys?.length ||
        row.keys?.some((key, at) => key !== keys?.[at]) === true
      )
        break;
    }
    const keyed = keys === undefined || items === 0 ? {} : { resultKeys: keys };
    if (items === rows.length && items === resultRows.length) return { ...rest, ...keyed };
    const item = new RegExp(`^${path}(\\d+)$`);
    const listed = resultRows.filter((row) => Number(item.exec(row.path)?.[1] ?? items) >= items);
    return {
      ...rest,
      ...keyed,
      ...(items === 0 ? {} : { resultItems: items }),
      resultRows: listed,
    };
  }

  /** {@link Rows}, {@link Stated} */
  async #files(
    sent: readonly { readonly files: readonly string[] }[],
    stored: ReadonlyMap<string, StoredFile | null>,
  ): Promise<PageFile[]> {
    if (stored.size === 0) return [];
    const ids = [...new Set(sent.flatMap((row) => row.files))].sort();
    const hosted = ids.flatMap((id) => {
      const held = stored.get(id) ?? null;
      return held === null ? [] : [held.storageId];
    });
    const sealed = new Set(
      hosted.length === 0
        ? []
        : await this.ctx.runQuery(this.installation.component.protocol.sealed, {
            storageIds: hosted,
          }),
    );
    const files: PageFile[] = [];
    for (const id of ids) {
      const held = stored.get(id) ?? null;
      const url = held === null ? null : await this.ctx.storage.getUrl(held.storageId);
      files.push({
        storageId: id,
        file:
          held === null || url === null
            ? null
            : {
                sha256: Answer.#sha256(held),
                size: held.document.size,
                ...(typeof held.document.contentType === "string"
                  ? { contentType: held.document.contentType }
                  : {}),
                creationTime: Math.floor(held.document._creationTime),
                url,
                sealed: sealed.has(held.storageId),
              },
      });
    }
    return files;
  }

  /** {@link Digest} */
  static #sha256(this: void, held: StoredFile): string {
    return Hex.encode(unbase64(held.document.sha256));
  }
}

type Part = ReturnType<typeof resultPart>;

/** {@link Unreturned} */
function resultPart(
  authored: unknown,
  held: readonly QueryRow[],
  withheld: Ranged | undefined,
  minted: readonly Minted[],
) {
  const matched = matchResult(authored, held);
  return {
    ...(minted.length === 0
      ? matched
      : { ...matched, result: stood(matched.result, held, minted) }),
    ...(withheld === undefined ? {} : { withheld }),
  };
}

/** {@link Stand} */
function stood(skeleton: unknown, rows: readonly QueryRow[], minted: readonly Minted[]): unknown {
  const byId = new Keyed<QueryRow>();
  for (const row of rows) byId.set(row.table, row.rowId, row);
  const spelled = new Map<string, string>();
  for (const { cursor, table, fields, rows: handed } of minted) {
    const last = handed.findLast((rowId) => byId.has(table, rowId));
    const row: ConvexValue | undefined =
      last === undefined ? undefined : byId.get(table, last)?.fields;
    spelled.set(
      cursor,
      Position.handed(
        cursor,
        record(row) === undefined
          ? undefined
          : new Position(fields.map((field) => fieldValue(row, field))),
      ),
    );
  }
  const spell = (value: unknown): unknown => {
    if (typeof value === "string") return spelled.get(value) ?? value;
    if (Array.isArray(value)) return value.map(spell);
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    return Object.fromEntries(Object.entries(fields).map(([key, child]) => [key, spell(child)]));
  };
  return spell(skeleton);
}

type ResultRow = { path: string; table: string; rowId: string; keys?: string[] };

/** {@link Projected} */
function matchResult(
  authored: unknown,
  rows: readonly QueryRow[],
): { result: unknown; resultRows: ResultRow[] } {
  const byId = new Map<string, QueryRow>();
  for (const row of rows) {
    if (!byId.has(row.rowId)) byId.set(row.rowId, row);
  }
  const resultRows: ResultRow[] = [];
  const encode = (value: unknown, path: string): unknown => {
    if (value instanceof Intact) {
      resultRows.push({ path, table: value.table, rowId: value.rowId });
      return null;
    }
    if (Array.isArray(value)) return value.map((child, index) => encode(child, `${path}/${index}`));
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    if (typeof fields._id === "string") {
      const candidate = byId.get(fields._id);
      const held = record(candidate?.fields);
      if (candidate !== undefined && held !== undefined) {
        const kept = Object.keys(fields).filter(
          (key) => Object.hasOwn(held, key) && Value.equal(fields[key], held[key]),
        );
        resultRows.push({
          path,
          table: candidate.table,
          rowId: fields._id,
          ...(kept.length === Object.keys(held).length ? {} : { keys: kept }),
        });
        if (kept.length === Object.keys(fields).length) return null;
        const spliced = new Set(kept);
        return Object.fromEntries(
          Object.entries(fields)
            .filter(([key]) => !spliced.has(key))
            .map(([key, child]) => [key, encode(child, `${path}/${pointerPart(key)}`)]),
        );
      }
    }
    return Object.fromEntries(
      Object.entries(fields).map(([key, child]) => [
        key,
        encode(child, `${path}/${pointerPart(key)}`),
      ]),
    );
  };
  return { result: encode(authored, ""), resultRows };
}
