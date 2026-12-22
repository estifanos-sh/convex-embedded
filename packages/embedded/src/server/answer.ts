import { v, type GenericId, type Infer, type Value as ConvexValue } from "convex/values";
import type {
  DocumentByName,
  GenericDataModel,
  GenericQueryCtx,
  SystemDataModel,
} from "convex/server";

import { Value } from "../client/value";
import { Writer } from "../lib/writer";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { record } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";
import { refusal } from "../runtime/context/values";
import { Embedded, inlineFields } from "../schema/embedded";
import { fieldValue } from "../schema/field";
import { pointerPart } from "../schema/id";
import { memberKey, type PageRead } from "./capture";
import { pagedValidator } from "./paged";
import type { Installation } from "./installation";
import { Position } from "./position";
import { Sized } from "./sized";
import { WithheldRow } from "./withheld";
import type { Minted, QueryRow } from "./query";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type { Ranked, Scope } from "../../../../docs/spec/sync/peers.yaml";
import type {
  Fingerprint,
  Lean,
  Projected,
  Reduced,
  Stand,
  Unreturned,
  Withholds,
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

/** {@link Lean} */
const changedFields = () => ({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  embedded: v.optional(v.any()),
  ...inlineFields(),
  files: v.optional(v.array(v.string())),
  /** {@link Ranked} */
  units: v.optional(v.bytes()),
});

/** {@link Lean}, {@link Unreturned} */
const pageChangeValidator = () =>
  v.union(
    v.object({
      ...changedFields(),
      caps: v.optional(v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() }))),
    }),
    v.string(),
  );

/** {@link Lean} */
export const pageRowsValidator = () =>
  v.object({
    changes: pagedValidator(pageChangeValidator()),
    files: pagedValidator(pageFileValidator()),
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
    /** {@link Lean} */
    resultItems: v.optional(v.number()),
    /** {@link Unreturned} */
    withheld: v.optional(v.literal(true)),
    /** {@link Grown} */
    splitRows: v.optional(v.number()),
    splitPrefixes: v.optional(v.array(v.string())),
    splitWithin: v.optional(v.literal(true)),
    resultHash: v.string(),
  });

/** {@link Reduced} */
export const askValidator = () =>
  v.object({
    /** {@link Scope} */
    scoped: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
    /** {@link Grown} */
    prefix: v.optional(v.string()),
  });
export type Ask = Infer<ReturnType<typeof askValidator>>;

/** {@link Reduced}, {@link Tail} */
export const answeredValidator = () =>
  v.object({
    changes: v.array(
      v.union(
        v.object({
          ...changedFields(),
          merged: v.optional(v.array(v.object({ field: v.string(), digest: v.string() }))),
        }),
        v.string(),
      ),
    ),
    files: v.array(pageFileValidator()),
    part: v.optional(resultPartValidator()),
    resultHash: v.string(),
  });
export type Answered = Infer<ReturnType<typeof answeredValidator>>;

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

  /** {@link Ranked} */
  static units(this: void, units: NonNullable<QueryRow["units"]>): ArrayBuffer {
    return Writer.encode((out) => {
      out.count(units.length);
      for (const { unit, marks, sources, cells, epoch } of units) {
        out.str(unit);
        out.bytes(new Uint8Array(marks));
        out.bytes(new Uint8Array(sources));
        out.count(cells.length);
        for (const { cell, source } of cells) {
          out.str(cell);
          out.count(source);
        }
        out.bool(epoch !== undefined);
        if (epoch !== undefined) out.raw(new Uint8Array(epoch));
      }
    }).slice().buffer;
  }

  /** {@link Unreturned} */
  static disclosed(this: void, value: unknown, rows: readonly QueryRow[]): ReadonlySet<QueryRow> {
    let named: Map<string, QueryRow> | undefined;
    const byName = () => {
      if (named !== undefined) return named;
      named = new Map();
      for (const row of rows) {
        const handed = record(row.handed);
        named.set(typeof handed?.revId === "string" ? handed.revId : row.rowId, row);
      }
      return named;
    };
    const returned = new Set<QueryRow>();
    objects(value, (held) => {
      const name = held._id ?? held.revId;
      const row = typeof name === "string" ? byName().get(name) : undefined;
      const fields = record(row?.handed ?? row?.fields);
      if (
        row !== undefined &&
        fields !== undefined &&
        row.lazy === undefined &&
        whole(held, fields)
      )
        returned.add(row);
    });
    return returned;
  }

  async read(
    value: unknown,
    rows: readonly QueryRow[],
    returned: ReadonlySet<QueryRow>,
    minted: readonly Minted[],
    ask: Ask,
    paged: PageRead | undefined,
    split?: { rows: number; prefixes: string[] },
  ): Promise<{ answered: Answered; bytes: number }> {
    const crossed = refusal(value);
    if (crossed !== undefined) throw crossed;
    /** {@link Grown} */
    const own = DocumentSize.value(value);
    if (own > LIMITS.functionResultBytes) return await new Sized(this.ctx.meta).refuse(own);
    const stored = new Map<string, StoredFile | null>();
    const sent: Sent[] = [];
    const none: string[] = [];
    const scoped = new Set((ask.scoped ?? []).map(({ table, rowId }) => memberKey(table, rowId)));
    const part = resultPart(value, rows, returned, minted);
    /** {@link Grown} */
    const read =
      paged !== undefined && record(value)?.continueCursor === paged.cursor ? paged : undefined;
    const sized = new Sized(this.ctx.meta);
    sized.set("resultHash", part.resultHash);
    sized.set("part", {
      ...Answer.#part(value, rows, part),
      ...(split === undefined ? {} : { splitRows: split.rows, splitPrefixes: split.prefixes }),
      ...(ask.prefix !== undefined &&
      read !== undefined &&
      !read.done &&
      Answer.prefixes(read)[0] === ask.prefix
        ? { splitWithin: true }
        : {}),
    });
    const send = async (held: Sent) => {
      sized.add("changes", Answer.#change(held));
      sent.push(held);
    };
    for (const row of rows) {
      if (!returned.has(row))
        await send({ row, files: none, text: WithheldRow.encode(row.table, row.rowId) });
      else
        await send({
          row,
          files: await this.#stored(row, stored),
          units: this.#units(row, scoped),
        });
    }
    await this.#files(sent, stored, sized);
    if (!sized.over) return { answered: sized.answered, bytes: sized.bytes };
    /** {@link Grown} */
    const page = record(value);
    if (typeof page?.continueCursor !== "string") return await sized.refuse();
    const splitCursor =
      typeof page.splitCursor === "string" && page.splitCursor === read?.split
        ? page.splitCursor
        : null;
    if (splitCursor === null && (read === undefined || read.ids.length < 2))
      return await sized.refuse();
    return await this.read(
      {
        page: [],
        isDone: false,
        continueCursor: page.continueCursor,
        splitCursor,
        pageStatus: "SplitRequired",
      },
      [],
      new Set(),
      minted,
      ask,
      paged,
      splitCursor === null && read !== undefined
        ? { rows: read.ids.length, prefixes: Answer.prefixes(read, Answer.halves(read.ids.length)) }
        : undefined,
    );
  }

  /** {@link Grown} */
  static halves(this: void, rows: number): number[] {
    const counts: number[] = [];
    for (let count = Math.max(1, Math.floor(rows / 2)); count >= 1; count = Math.floor(count / 2))
      counts.push(count);
    return counts;
  }

  /** {@link Grown} */
  static prefixes(
    this: void,
    { source, ids }: { source: string; ids: readonly string[] },
    counts = [ids.length],
  ): string[] {
    const hasher = new Hasher(Domain.SPLIT_PREFIX).text(source);
    const at = new Map<number, string>();
    ids.forEach((id, index) => {
      hasher.text(id);
      if (counts.includes(index + 1)) at.set(index + 1, Hex.encode(hasher.copy().finish()));
    });
    return counts.map((count) => at.get(count) ?? "");
  }

  /** {@link Ranked}, {@link Scope} */
  #units({ table, rowId, units }: QueryRow, scoped: ReadonlySet<string>): ArrayBuffer | undefined {
    return units === undefined ||
      (!this.installation.roomed(table) && !scoped.has(memberKey(table, rowId)))
      ? undefined
      : Answer.units(units);
  }

  static #change(this: void, { row, files, text, units }: Sent): Answered["changes"][number] {
    if (text !== undefined) return text;
    const { table, rowId } = row;
    const { _id: _named, ...body } = record(row.fields) ?? {};
    return {
      table,
      rowId,
      fields: body,
      ...(row.embedded === undefined ? {} : { embedded: row.embedded }),
      ...Embedded.inline(row),
      ...(files.length === 0 ? {} : { files }),
      ...(row.mergeFields.length === 0
        ? {}
        : {
            merged: row.mergeFields.map((field) => ({
              field,
              digest: row.disclosed?.find((each) => each.field === field)?.digest ?? "",
            })),
          }),
      ...(units === undefined ? {} : { units }),
    };
  }

  /** {@link Withholds} */

  /** {@link Union} */
  async #stored(row: QueryRow, stored: Map<string, StoredFile | null>): Promise<string[]> {
    const ids = new Set<string>();
    for (const reference of this.installation.walks.get(row.table)?.references(row.fields) ?? [])
      if (reference.tables.includes("_storage")) ids.add(reference.id);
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
    const spelled = keys?.join("\u0000");
    let items = 0;
    for (; items < rows.length; items += 1) {
      const row = placed.get(`${path}${items}`);
      if (
        row === undefined ||
        rows[items]?.table !== row.table ||
        rows[items]?.rowId !== row.rowId ||
        row.keys?.join("\u0000") !== spelled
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
    sent: readonly Sent[],
    stored: ReadonlyMap<string, StoredFile | null>,
    sized: Sized,
  ): Promise<void> {
    if (stored.size === 0) return;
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
    for (const id of ids) {
      const held = stored.get(id) ?? null;
      const url = held === null ? null : await this.ctx.storage.getUrl(held.storageId);
      sized.add("files", {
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
  }

  /** {@link Digest} */
  static #sha256(this: void, held: StoredFile): string {
    return Hex.encode(unbase64(held.document.sha256));
  }
}

type Part = ReturnType<typeof resultPart>;

type Sent = { row: QueryRow; files: string[]; text?: string; units?: ArrayBuffer };

function objects(value: unknown, visit: (held: Record<string, unknown>) => void): void {
  if (Array.isArray(value)) {
    for (const child of value) objects(child, visit);
    return;
  }
  const fields = record(value);
  if (fields === undefined || value instanceof ArrayBuffer) return;
  visit(fields);
  for (const child of Object.values(fields)) objects(child, visit);
}

function whole(held: Record<string, unknown>, row: Record<string, unknown>): boolean {
  return Object.entries(row).every(
    ([key, child]) => Object.hasOwn(held, key) && Value.equal(held[key], child),
  );
}

function resultPart(
  authored: unknown,
  rows: readonly QueryRow[],
  returned: ReadonlySet<QueryRow>,
  minted: readonly Minted[],
) {
  const held = rows.filter((row) => returned.has(row));
  const matched = matchResult(authored, held);
  const part = {
    ...(minted.length === 0
      ? matched
      : { ...matched, result: stood(matched.result, held, minted) }),
    ...(held.length === rows.length ? {} : { withheld: true as const }),
  };
  return { ...part, resultHash: hashValue(Domain.SKELETON, part) };
}

/** {@link Stand} */
function stood(skeleton: unknown, rows: readonly QueryRow[], minted: readonly Minted[]): unknown {
  const byId = new Map(rows.map((row) => [memberKey(row.table, row.rowId), row]));
  const spelled = new Map<string, string>();
  for (const { cursor, table, fields, rows: handed } of minted) {
    const last = handed.findLast((rowId) => byId.has(memberKey(table, rowId)));
    const row: ConvexValue | undefined =
      last === undefined ? undefined : byId.get(memberKey(table, last))?.fields;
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
  rows: QueryRow[],
): { result: unknown; resultRows: ResultRow[] } {
  const byId = new Map<string, QueryRow>();
  for (const row of rows) {
    if (!byId.has(row.rowId)) byId.set(row.rowId, row);
  }
  const resultRows: ResultRow[] = [];
  const encode = (value: unknown, path: string): unknown => {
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
