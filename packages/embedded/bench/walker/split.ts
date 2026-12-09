/** {@link Grown}: each run's and read's return, pieces and refusals of a page past one return. */
import {
  componentsGeneric,
  type GenericDataModel,
  type GenericQueryCtx,
  type TransactionMetrics,
} from "convex/server";

import { Meter } from "../../src/component/meter";
import { Limit } from "../../src/lib/limit";
import { LIMITS } from "../../src/lib/limits";
import { record } from "../../src/lib/record";
import { DocumentSize } from "../../src/lib/size";
import { Answer } from "../../src/server/answer";
import { Budget } from "../../src/server/budget";
import { referencePath } from "../../src/server/hosted";
import type { Installation } from "../../src/server/installation";
import { Page } from "../../src/server/page";
import { Crossed } from "../../src/server/crossed";
import { Paged } from "../../src/server/paged";
import { type QueryRow, transportResultValidator } from "../../src/server/query";
import { Transport } from "../../src/server/transport";
import type { Grown } from "../../../../docs/spec/queries/pagination.yaml";

const TABLE = "pulled";
const QUERY = "pulled:rows";
const FIELD = "body";

type Layout = {
  name: string;
  bytes: number;
  n: number;
  m: number;
  augmented: boolean;
  maximumRowsRead?: number;
};

type Counted = {
  pulls: number;
  run: number;
  read: number;
  refused: number;
  unpredicted: number;
  misplaced: number;
};

type Gate = { item: string; gate: string; unit: string; key: keyof Counted; most: number };

export class SplitCost {
  static async run(rows: number, layout: Layout): Promise<Counted> {
    const component = componentsGeneric().embedded;
    const mergeFields = new Map([[TABLE, new Map([[FIELD, { field: FIELD }]])]]);
    const installation = {
      component,
      walks: new Map(),
      mergeFields,
      roomed: () => false,
    } as unknown as Installation;
    const keysPath = referencePath(component.rows.page);
    const ring = {
      mac: new Uint8Array(32).fill(1).buffer,
      key: new Uint8Array(16).fill(2).buffer,
      caps: new Uint8Array(32).fill(3).buffer,
    };
    const table = Array.from({ length: rows }, (_, n) => ({
      _id: `${TABLE}|${String(n).padStart(28, "0")}`,
      _creationTime: n,
      run: "split",
      n,
      [FIELD]: `${n}:`.padEnd(layout.bytes, "x"),
    }));
    const counted: Counted = {
      pulls: 0,
      run: 0,
      read: 0,
      refused: 0,
      unpredicted: 0,
      misplaced: 0,
    };
    const used = { bytesRead: 0, documentsRead: 0 };
    let predicted = 0;
    const position = (at: number) => new Uint8Array([at >> 8, at & 255]).buffer;
    const metric = (spent: number, limit: number) => ({ used: spent, remaining: limit - spent });
    const metrics = (): TransactionMetrics => ({
      bytesRead: metric(used.bytesRead, Limit.OF.bytesRead),
      documentsRead: metric(used.documentsRead, Limit.OF.documentsRead),
      databaseQueries: metric(0, Limit.OF.databaseQueries),
      bytesWritten: metric(0, Limit.OF.bytesWritten),
      documentsWritten: metric(0, Limit.OF.documentsWritten),
      functionsScheduled: metric(0, Limit.OF.functionsScheduled),
      scheduledFunctionArgsBytes: metric(0, Limit.OF.scheduledFunctionArgsBytes),
      filesWritten: metric(0, Limit.OF.filesWritten),
      fileWriteBytes: metric(0, Limit.OF.fileWriteBytes),
      filesRead: metric(0, Limit.OF.filesRead),
      fileReadBytes: metric(0, Limit.OF.fileReadBytes),
    });
    const meta = {
      getTransactionMetrics: async () => metrics(),
      getSnapshotTs: () => 1n,
      getFunctionMetadata: async () => ({ name: "embedded:pull", visibility: "public" }),
    };
    const fake = {
      meta,
      auth: { getUserIdentity: async () => null },
      db: { system: { normalizeId: () => null, get: async () => null } },
      storage: { getUrl: async () => null },
      runQuery: async (
        reference: unknown,
        args: Record<string, unknown>,
        options?: { transactionLimits?: { bytesRead?: number; documentsRead?: number } },
      ) => {
        if (referencePath(reference) === keysPath) return ring;
        const asked = record(record(args[Transport.FIELD])?.ask);
        const known = asked?.known instanceof ArrayBuffer ? asked.known : new ArrayBuffer(0);
        const room = typeof asked?.bytes === "number" ? asked.bytes : undefined;
        const ask = {
          known,
          whole: asked?.whole === true,
          ...(room === undefined ? {} : { bytes: room }),
        };
        const pagination = record(args.paginationOpts);
        const from = typeof pagination?.cursor === "string" ? Number(pagination.cursor) : 0;
        const wanted = Number(pagination?.numItems ?? rows);
        const end = typeof pagination?.endCursor === "string" ? Number(pagination.endCursor) : rows;
        const limits = options?.transactionLimits ?? {};
        const start = { ...used };
        const budget = await Budget.open(new Meter(ctx), room, [
          ...(mergeFields.get(TABLE)?.keys() ?? []),
        ]);
        const page: (typeof table)[number][] = [];
        let at = from;
        for (const row of table.slice(from, end)) {
          if (pagination?.endCursor === undefined && page.length >= wanted) break;
          const size = DocumentSize.value(row);
          used.bytesRead += size;
          used.documentsRead += 1;
          if (
            used.bytesRead - start.bytesRead > (limits.bytesRead ?? Infinity) ||
            used.documentsRead - start.documentsRead > (limits.documentsRead ?? Infinity)
          ) {
            counted.refused += 1;
            return Crossed.encode(transportResultValidator(), {
              embeddedResult: "refused",
              message: Limit.text("bytesRead", limits.bytesRead),
              reads: [],
            });
          }
          budget.read(size);
          page.push(row);
          budget.take(TABLE, row._id, size);
          at += 1;
          if (layout.maximumRowsRead !== undefined && page.length >= layout.maximumRowsRead) break;
          if (budget.spent) break;
        }
        predicted += budget.returned;
        const isDone = at >= rows;
        const continueCursor = String(at);
        const joined: QueryRow[] = page.map((fields) => ({
          table: TABLE,
          rowId: fields._id,
          fields,
          mergeFields: [FIELD],
        }));
        const items = layout.augmented ? page.map((row) => ({ ...row, x: 0 })) : page;
        const value = { page: items, isDone, continueCursor, splitCursor: null, pageStatus: null };
        const answered = await Answer.of(
          ctx,
          installation,
          value,
          joined,
          Answer.disclosed(value, joined),
          [],
          ask,
        );
        const returned = {
          embeddedResult: "answered",
          answered,
          continueCursor,
          isDone,
          reads: [
            {
              table: TABLE,
              lo: position(from),
              hi: position(at),
              page: { order: "asc", edge: position(at), rows: page.length },
            },
          ],
          bytes: DocumentSize.value(answered),
        };
        const crossed = Crossed.encode(transportResultValidator(), returned);
        counted.run = Math.max(counted.run, DocumentSize.value(crossed));
        return crossed;
      },
    };
    const ctx = fake as unknown as GenericQueryCtx<GenericDataModel>;
    const page = new Page(installation);
    const seen: number[] = [];
    const taken = (answer: Awaited<ReturnType<Page["read"]>>) => {
      counted.pulls += 1;
      counted.read = Math.max(counted.read, DocumentSize.value(answer));
      if (!("pages" in answer)) return [];
      if (!layout.augmented)
        counted.unpredicted = Math.max(
          counted.unpredicted,
          DocumentSize.value(answer.pages) - predicted,
        );
      for (const piece of answer.pages)
        if ("changes" in piece)
          for (const change of Paged.decode(piece.changes))
            if (typeof change !== "string") seen.push(Number(record(change.fields)?.n));
      return answer.spans.filter((span) => span.dirty);
    };
    const fresh = () => {
      used.bytesRead = 0;
      used.documentsRead = 0;
      predicted = 0;
    };
    fresh();
    let pending = taken(
      await page.read(ctx, {
        kind: "open",
        functionName: QUERY,
        args: {
          run: "split",
          paginationOpts: {
            numItems: rows,
            cursor: null,
            ...(layout.maximumRowsRead === undefined
              ? {}
              : { maximumRowsRead: layout.maximumRowsRead }),
          },
        },
      }),
    );
    while (pending.length > 0 && counted.pulls < 4 * rows) {
      const next = [];
      for (const { dirty: _dirty, ...span } of pending) {
        fresh();
        const answer = await page.read(ctx, {
          kind: "rerun",
          ...span,
          known: new ArrayBuffer(0),
        });
        next.push(...taken(answer));
      }
      pending = next;
    }
    counted.misplaced = Math.abs(seen.length - rows) + seen.filter((n, at) => n !== at).length;
    return counted;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const layouts: Layout[] = [
      { name: "4 KB rows", bytes: 4_000, n: 640, m: 6_400, augmented: false },
      { name: "900 KB rows", bytes: 900_000, n: 2, m: 24, augmented: false },
      {
        name: "4 KB rows returned augmented, 1,200 rows a run",
        bytes: 4_000,
        n: 640,
        m: 6_400,
        augmented: true,
        maximumRowsRead: 1_200,
      },
    ];
    const lines: string[] = [];
    for (const layout of layouts) {
      const at = await SplitCost.run(layout.n, layout);
      const atM = await SplitCost.run(layout.m, layout);
      const gates: Gate[] = [
        {
          item: "S1",
          gate: "split run return",
          unit: "bytes one run returns",
          key: "run",
          most: LIMITS.functionResultBytes,
        },
        {
          item: "S2",
          gate: "split read return",
          unit: "bytes one read returns",
          key: "read",
          most: LIMITS.functionResultBytes,
        },
        { item: "S3", gate: "split refused", unit: "runs refused", key: "refused", most: 0 },
        {
          item: "S4",
          gate: "split misplaced",
          unit: "rows missing, repeated or out of order",
          key: "misplaced",
          most: 0,
        },
        {
          item: "S5",
          gate: "split pulls",
          unit: "reads an open takes",
          key: "pulls",
          most:
            Math.max(
              Math.ceil((2 * layout.m * layout.bytes) / Budget.LINE),
              Math.ceil(layout.m / (layout.maximumRowsRead ?? layout.m)),
            ) + 1,
        },
      ];
      if (!layout.augmented)
        gates.push({
          item: "S6",
          gate: "split unpredicted",
          unit: "bytes a read returns past its walks' prediction",
          key: "unpredicted",
          most: 0,
        });
      for (const { item, gate, unit, key, most } of gates) {
        const pass = at[key] <= most && atM[key] <= most;
        lines.push(
          `gate ${JSON.stringify({ item, gate: `${gate}, ${layout.name} (TS)`, unit, n: layout.n, m: layout.m, at: at[key], atM: atM[key], bound: `<= ${most}`, pass })}`,
        );
      }
    }
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
