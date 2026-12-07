/**
 * {@link Known}: a held page of `n` and `10n` rows, one changed, re-run in `PIECE`-row pieces;
 * counts the fingerprint bytes its transports take per held row and the rows its answer carries.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { fingerprint, hashDocument } from "../../src/lib/hash";
import { record } from "../../src/lib/record";
import { Limit } from "../../src/lib/limit";
import { Answer, type Ask } from "../../src/server/answer";
import { Bounds } from "../../src/server/bounds";
import { referencePath } from "../../src/server/hosted";
import type { EmbeddedComponent } from "../../src/server/define";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Page } from "../../src/server/page";
import { Crossed } from "../../src/server/crossed";
import { Paged } from "../../src/server/paged";
import { type QueryRow, transportResultValidator } from "../../src/server/query";
import { Transport } from "../../src/server/transport";
import type { Known } from "../../../../docs/spec/sync/pages.yaml";

const PIECE = 64;
const TABLE = "notes";
const QUERY = "notes:list";

type Counted = { bytes: number; rows: number; runs: number };

export class KnownCost {
  static async run(rows: number): Promise<Counted & { watched: number }> {
    const component: EmbeddedComponent = componentsGeneric().embedded as never;
    const installation = new Installation({
      component,
      schema: new Computed(
        defineEmbeddedSchema({ notes: replicatedTable({ n: v.number(), body: v.string() }) }),
      ),
    });
    const keysPath = referencePath(component.rows.page);
    const ring = {
      mac: new Uint8Array(32).fill(1).buffer,
      key: new Uint8Array(16).fill(2).buffer,
      caps: new Uint8Array(32).fill(3).buffer,
    };
    const held = Array.from({ length: rows }, (_, at) => ({
      _id: `${TABLE}|${at}`,
      _creationTime: at,
      n: at,
      body: `row ${at}`,
    }));
    const now = held.map((row) => (row.n === rows >> 1 ? { ...row, body: "edited" } : row));
    const counted: Counted = { bytes: 0, rows: 0, runs: 0 };
    const position = (at: number) => new Uint8Array([at >> 8, at & 255]).buffer;
    const fake = {
      db: { system: { normalizeId: () => null, get: async () => null } },
      storage: { getUrl: async () => null },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(Limit.METRICS.map((metric) => [metric, { used: 0, remaining: 1e12 }])),
        getSnapshotTs: () => 1n,
        getFunctionMetadata: async () => ({ name: "embedded:pull", visibility: "public" }),
      },
      runQuery: async (reference: unknown, args: Record<string, unknown>) => {
        if (referencePath(reference) === keysPath) return ring;
        const transport = record(args[Transport.FIELD]);
        const asked = record(transport?.ask);
        const held = asked?.known;
        if (!(held instanceof ArrayBuffer)) throw new TypeError("a transport call names no prints");
        const ask: Ask = { known: held, whole: asked?.whole === true };
        const pagination = record(args.paginationOpts);
        const from = typeof pagination?.cursor === "string" ? Number(pagination.cursor) : 0;
        const end = typeof pagination?.endCursor === "string" ? Number(pagination.endCursor) : rows;
        const to = Math.min(from + PIECE, end);
        counted.bytes += held.byteLength;
        counted.runs += 1;
        const page = now.slice(from, to);
        const joined: QueryRow[] = page.map((fields) => ({
          table: TABLE,
          rowId: fields._id,
          fields,
          mergeFields: [],
        }));
        const continueCursor = String(to);
        const value = { page, isDone: to >= rows, continueCursor };
        const answered = await Answer.of(
          ctx,
          installation,
          value,
          joined,
          Answer.disclosed(value, joined),
          [],
          ask,
        );
        return Crossed.encode(transportResultValidator(), {
          embeddedResult: "answered",
          answered,
          continueCursor,
          isDone: to >= rows,
          reads: [
            {
              table: TABLE,
              lo: position(from),
              hi: position(to),
              page: { order: "asc", edge: position(to), rows: page.length },
            },
          ],
        });
      },
    };
    const ctx = fake as never;
    const known = new Uint8Array(rows * 8);
    for (const [at, row] of held.entries())
      known.set(fingerprint(TABLE, row._id, hashDocument(row), [], []), at * 8);
    const bounds = new Bounds(ctx, component.rows.page, ring);
    const sealed = await bounds.seal({
      lo: position(0),
      hi: position(rows),
      edge: position(rows),
    });
    const span = {
      query: QUERY,
      args: { paginationOpts: { numItems: rows, cursor: null } },
      cursor: null,
      endCursor: String(rows),
      order: "asc" as const,
      ...sealed,
      known: known.buffer,
    };
    const page = new Page(installation);
    const answer = await page.read(ctx, { kind: "rerun", ...span });
    for (const piece of "pages" in answer ? answer.pages : [])
      counted.rows += "changes" in piece ? Paged.decode(piece.changes).length : 0;
    const { runs: reran, bytes } = counted;
    await page.rows(ctx, { kind: "rows", ...span });
    return {
      bytes: Math.round(bytes / rows),
      rows: counted.rows,
      runs: reran,
      watched: counted.runs - reran,
    };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const [small, large] = [await KnownCost.run(640), await KnownCost.run(6_400)];
    const gates = [
      ["K1", "rerun fingerprints", "transport bytes a held row", small.bytes, large.bytes, 2 * 8],
      ["K2", "rerun rows", "rows an answer carries", small.rows, large.rows, 2],
      ["K3", "rows runs", "runs a split watch makes", small.watched, large.watched, 2],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n: 640, m: 6_400, at, atM, runs: [small.runs, large.runs], bound: `<= ${most}`, pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
