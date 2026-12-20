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
import { Hex } from "../lib/digest";
import { unitsValidator } from "../component/pages";
import { Lineage } from "../component/sequenced/lineage";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { Prints } from "../lib/prints";
import { record } from "../lib/record";
import { refusal } from "../runtime/context/values";
import { fieldValue } from "../schema/field";
import { pointerPart } from "../schema/id";
import { memberKey } from "./capture";
import { pagedValidator } from "./paged";
import type { Installation } from "./installation";
import { KnownPrints } from "./known";
import { Position } from "./position";
import { Sized } from "./sized";
import { WithheldRow } from "./withheld";
import { WithheldSum } from "./withholds";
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
  Watch,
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

/** {@link Lean}, {@link Unreturned} */
const pageChangeValidator = () =>
  v.union(
    v.object({
      table: v.string(),
      rowId: v.string(),
      fields: v.any(),
      embedded: v.optional(v.any()),
      files: v.optional(v.array(v.string())),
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
    resultHash: v.string(),
  });

/** {@link Reduced} */
export const askValidator = () =>
  v.object({
    known: v.bytes(),
    whole: v.boolean(),
    result: v.optional(v.string()),
    past: v.optional(v.literal(true)),
    bytes: v.optional(v.number()),
    prints: v.optional(v.literal(false)),
    follows: v.optional(v.array(v.string())),
    /** {@link Withholds} */
    withholds: v.optional(v.bytes()),
    /** {@link Scope} */
    scoped: v.optional(unitsValidator()),
  });
export type Ask = Infer<ReturnType<typeof askValidator>>;

/** {@link Reduced}, {@link Tail} */
export const answeredValidator = () =>
  v.object({
    prints: v.bytes(),
    /** {@link Ranked} */
    rooms: v.optional(v.bytes()),
    members: v.optional(v.array(v.object({ table: v.string(), rowId: v.string() }))),
    changes: v.array(
      v.union(
        v.object({
          table: v.string(),
          rowId: v.string(),
          fields: v.any(),
          embedded: v.optional(v.any()),
          files: v.optional(v.array(v.string())),
          merged: v.optional(v.array(v.string())),
        }),
        v.string(),
      ),
    ),
    files: v.array(pageFileValidator()),
    part: v.optional(resultPartValidator()),
    resultHash: v.string(),
    followed: v.optional(v.array(v.string())),
    /** {@link Withholds} */
    withholds: v.optional(v.bytes()),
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
  static rooms(
    this: void,
    rows: readonly {
      table: string;
      rowId: string;
      units: readonly {
        unit: string;
        marks: ArrayBuffer;
        sources: ArrayBuffer;
        cells: readonly { cell: string; source: number }[];
        epoch?: ArrayBuffer;
      }[];
    }[],
  ): Uint8Array<ArrayBuffer> {
    return Writer.encode((out) => {
      out.count(rows.length);
      for (const { table, rowId, units } of rows) {
        out.str(table);
        out.str(rowId);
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
      }
    });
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
  ): Promise<Answered> {
    const crossed = refusal(value);
    if (crossed !== undefined) throw crossed;
    const stored = new Map<string, StoredFile | null>();
    const known = new KnownPrints(ask.known);
    const printing = ask.prints !== false;
    const prints = new Uint8Array(printing ? rows.length * 8 : 0);
    const printed = new DataView(prints.buffer);
    const hashes = new Prints();
    const sent: Sent[] = [];
    const none: string[] = [];
    const withholds = new WithheldSum();
    const part = resultPart(value, rows, returned, minted);
    const sized = new Sized(this.ctx.meta);
    await sized.set("prints", prints.buffer);
    await sized.set("resultHash", part.resultHash);
    if (part.resultHash !== ask.result) await sized.set("part", Answer.#part(value, rows, part));
    const send = async (held: Sent) => {
      await sized.add("changes", Answer.#change(held));
      sent.push(held);
    };
    for (let at = 0; at < rows.length; at += 1) {
      const row = rows[at];
      if (row === undefined) continue;
      if (!returned.has(row)) {
        if (printing) prints.set(hashes.withheld(row.table, row.rowId), at * 8);
        if (!printing || ask.whole || !known.has(printed, at * 8)) {
          await send({ row, files: none, text: WithheldRow.encode(row.table, row.rowId) });
          withholds.unknown();
        } else withholds.add(memberKey(row.table, row.rowId), printed, at * 8);
        continue;
      }
      const files = await this.#stored(row, stored);
      if (!printing) {
        await send({ row, files });
        continue;
      }
      const print = hashes.member(
        row.table,
        row.rowId,
        hashes.plain(
          row.embedded === undefined ? row.fields : { ...row.fields, embedded: row.embedded },
        ),
        [],
        files.map((id): [string, string | null] => {
          const file = stored.get(id) ?? null;
          return [id, file === null ? null : Answer.#sha256(file)];
        }),
      );
      prints.set(print, at * 8);
      if (!known.has(printed, at * 8)) await send({ row, files });
    }
    if (!ask.whole && printing && withholds.names(ask.withholds)) {
      await sized.set("prints", Answer.#returned(prints, rows, returned));
      await sized.set("withholds", withholds.encode());
    }
    if (ask.follows !== undefined) {
      const follows = new Set(ask.follows);
      await sized.set(
        "followed",
        rows.flatMap((row) =>
          !returned.has(row)
            ? []
            : row.mergeFields
                .map((field) => Lineage.ref(row.table, row.rowId, field))
                .filter((ref) => follows.has(ref)),
        ),
      );
    }
    if (ask.whole && sent.length !== rows.length)
      await sized.set(
        "members",
        rows.map(({ table, rowId }) => ({ table, rowId })),
      );
    await this.#files(sent, stored, sized);
    await this.#roomed(rows, ask.scoped ?? [], sized);
    return sized.answered;
  }

  /** {@link Ranked}, {@link Scope} */
  async #roomed(
    rows: readonly QueryRow[],
    scoped: NonNullable<Ask["scoped"]>,
    sized: Sized,
  ): Promise<void> {
    const roomed = rows.filter(({ table }) => this.installation.roomed(table));
    const named = new Map(scoped.map((held) => [memberKey(held.table, held.rowId), held]));
    const plain = rows.flatMap(({ table, rowId }) => {
      const held = this.installation.roomed(table) ? undefined : named.get(memberKey(table, rowId));
      return held === undefined ? [] : [held];
    });
    if (roomed.length === 0 && plain.length === 0) return;
    const units =
      roomed.length === 0
        ? []
        : await this.ctx.runQuery(this.installation.component.rows.units, {
            rows: roomed.map(({ table, rowId }) => ({ table, rowId })),
          });
    await sized.set("rooms", Answer.rooms([...units, ...plain]).slice().buffer);
  }

  static #change(this: void, { row, files, text }: Sent): Answered["changes"][number] {
    if (text !== undefined) return text;
    const { table, rowId } = row;
    const { _id: _named, ...body } = record(row.fields) ?? {};
    return {
      table,
      rowId,
      fields: body,
      ...(row.embedded === undefined ? {} : { embedded: row.embedded }),
      ...(files.length === 0 ? {} : { files }),
      ...(row.mergeFields.length === 0 ? {} : { merged: row.mergeFields }),
    };
  }

  /** {@link Withholds} */
  static #returned(
    this: void,
    prints: Uint8Array,
    rows: readonly QueryRow[],
    returned: ReadonlySet<QueryRow>,
  ): ArrayBuffer {
    const places = rows.flatMap((row, place) => (returned.has(row) ? [place] : []));
    const kept = new Uint8Array(places.length * 8);
    places.forEach((place, at) => kept.set(prints.subarray(place * 8, place * 8 + 8), at * 8));
    return kept.buffer;
  }

  /** {@link Watch} */
  static kept(this: void, answered: Answered, known: KnownPrints): Answered {
    const prints = new DataView(answered.prints);
    const changes = answered.changes.filter(
      (change, at) => typeof change === "string" || !known.has(prints, at * 8),
    );
    if (changes.length === answered.changes.length) return answered;
    const named = new Set(
      changes.flatMap((change) => (typeof change === "string" ? [] : (change.files ?? []))),
    );
    return {
      ...answered,
      members: answered.changes.map((change) => {
        const { table, rowId } = typeof change === "string" ? WithheldRow.decode(change) : change;
        return { table, rowId };
      }),
      changes,
      files: answered.files.filter(({ storageId }) => named.has(storageId)),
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
      await sized.add("files", {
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

type Sent = { row: QueryRow; files: string[]; text?: string };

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
          : new Position(
              fields.map((field) => fieldValue(row, field)),
              true,
            ),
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
