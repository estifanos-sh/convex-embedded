import { v, type GenericId, type Infer, type Value as ConvexValue } from "convex/values";
import type {
  DocumentByName,
  GenericDataModel,
  GenericQueryCtx,
  SystemDataModel,
} from "convex/server";

import { Value } from "../client/value";
import { unbase64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { hashValue } from "../lib/hash";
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
import type { Minted, QueryRow } from "./query";
import type { Tail } from "../../../../docs/spec/fields/feeds.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Ranked, Scope } from "../../../../docs/spec/sync/peers.yaml";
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

/** {@link Capability} */
const mergedFields = () => ({
  merged: v.optional(v.array(v.object({ field: v.string(), digest: v.string() }))),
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
    withheld: v.optional(v.literal(true)),
    /** {@link Unreturned} */
    asked: v.optional(v.string()),
    /** {@link Lean} */
    resultItems: v.optional(v.number()),
    resultHash: v.string(),
  });

/** {@link Scope} */
const scopedValidator = () => v.object({ table: v.string(), rowId: v.string() });

/** {@link Reduced} */
export const askValidator = () =>
  v.object({
    /** {@link Scope} */
    scoped: v.optional(v.array(scopedValidator())),
    /** {@link Unreturned} */
    withheld: v.optional(v.string()),
    /** {@link Known} */
    known: v.optional(v.bytes()),
  });
export type Ask = Infer<ReturnType<typeof askValidator>>;

/** {@link Reduced}, {@link Tail} */
export const answeredValidator = () =>
  v.object({
    changes: v.array(
      v.union(
        v.object({ ...changedFields(), ...mergedFields() }),
        v.object({ ...knownValidator().fields, ...mergedFields() }),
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

  /** {@link Unreturned} */
  async read(
    value: unknown,
    ran: readonly QueryRow[],
    returned: ReadonlySet<QueryRow>,
    minted: readonly Minted[],
    ask: Ask,
  ): Promise<Answered> {
    const refused = refusal(value);
    if (refused !== undefined) throw refused;
    /** {@link Grown}, {@link Bounded} */
    const crossed = Limit.crossed(value);
    if (crossed !== undefined) {
      const { name } = await this.ctx.meta.getFunctionMetadata();
      throw inadmissible("limitExceeded", Limit.returned(name, crossed));
    }
    const rows = ran.filter((row) => returned.has(row));
    const stored = new Map<string, StoredFile | null>();
    const sent: Sent[] = [];
    const scoped = new Keyed<true>();
    for (const { table, rowId } of ask.scoped ?? []) scoped.set(table, rowId, true);
    const part = resultPart(value, rows, unreturned(ran, returned, ask.withheld), minted);
    for (const row of rows)
      sent.push({ row, files: await this.#stored(row, stored), units: this.#units(row, scoped) });
    const known = Answer.#known(ask.known);
    const prints = new Prints();
    const changes = sent.map((held) => Answer.#change(held));
    const files = await this.#files(sent, stored);
    const sha = new Map(files.map(({ storageId, file }) => [storageId, file?.sha256 ?? null]));
    const answered =
      known.size === 0
        ? changes
        : changes.map((change, at) => {
            const held = sent[at];
            if (held === undefined || "print" in change || held.row.merged.length > 0)
              return change;
            const print = prints.member(
              change.table,
              change.rowId,
              prints.plain(Answer.#plain(change)),
              [],
              held.files.map((id): [string, string | null] => [id, sha.get(id) ?? null]),
              held.units,
            );
            return known.has(Hex.encode(print))
              ? { table: change.table, rowId: change.rowId, print: Answer.#buffer(print) }
              : change;
          });
    const whole = new Set(
      answered.flatMap((change, at) => ("print" in change ? [] : (sent[at]?.files ?? []))),
    );
    return {
      changes: answered,
      files: known.size === 0 ? files : files.filter(({ storageId }) => whole.has(storageId)),
      part: Answer.#part(value, rows, part),
      resultHash: part.resultHash,
    };
  }

  /** {@link Known} */
  static #known(this: void, known: ArrayBuffer | undefined): Set<string> {
    const bytes = new Uint8Array(known ?? new ArrayBuffer(0));
    const held = new Set<string>();
    for (let at = 0; at + 8 <= bytes.length; at += 8)
      held.add(Hex.encode(bytes.subarray(at, at + 8)));
    return held;
  }

  /** {@link Known}, {@link Fingerprint} */
  static #plain(this: void, change: Extract<Answered["changes"][number], { fields: unknown }>) {
    const fields = record(change.fields) ?? {};
    return change.embedded === undefined ? fields : { ...fields, embedded: change.embedded };
  }

  static #buffer(this: void, bytes: Uint8Array): ArrayBuffer {
    return new Uint8Array(bytes).buffer;
  }

  /** {@link Ranked}, {@link Scope} */
  #units({ table, rowId, units }: QueryRow, scoped: Keyed<true>): ArrayBuffer | undefined {
    return units === undefined || (!this.installation.roomed(table) && !scoped.has(table, rowId))
      ? undefined
      : Embedded.encode(units);
  }

  static #change(this: void, { row, files, units }: Sent): Answered["changes"][number] {
    const { table, rowId } = row;
    const { _id: _named, ...body } = record(row.fields) ?? {};
    return {
      table,
      rowId,
      fields: body,
      ...(row.embedded === undefined ? {} : { embedded: row.embedded }),
      ...Embedded.inline(row),
      ...(files.length === 0 ? {} : { files }),
      ...(row.merged.length === 0 ? {} : { merged: row.merged }),
      ...(units === undefined ? {} : { units }),
    };
  }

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
    sent: readonly Sent[],
    stored: ReadonlyMap<string, StoredFile | null>,
  ): Promise<Answered["files"]> {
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
    const files: Answered["files"] = [];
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

type Sent = { row: QueryRow; files: string[]; units?: ArrayBuffer };

/** {@link Unreturned} */
function unreturned(
  ran: readonly QueryRow[],
  returned: ReadonlySet<QueryRow>,
  asked: string | undefined,
): { withheld: true } | { asked: string } | undefined {
  const texts = [
    ...new Set(ran.filter((row) => !returned.has(row)).map((row) => `${row.table}|${row.rowId}`)),
  ].sort();
  if (texts.length === 0) return undefined;
  const hasher = new Hasher(Domain.UNRETURNED);
  for (const text of texts) hasher.text(text);
  const digest = Hex.encode(hasher.finish());
  return digest === asked ? { asked } : { withheld: true };
}

/** {@link Unreturned} */
function resultPart(
  authored: unknown,
  held: readonly QueryRow[],
  unreturned: { withheld: true } | { asked: string } | undefined,
  minted: readonly Minted[],
) {
  const matched = matchResult(authored, held);
  const part = {
    ...(minted.length === 0
      ? matched
      : { ...matched, result: stood(matched.result, held, minted) }),
    ...unreturned,
  };
  return { ...part, resultHash: hashValue(Domain.SKELETON, part) };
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
