import { ConvexError, type Value } from "convex/values";
import type { GenericDataModel, GenericDocument, GenericMutationCtx } from "convex/server";

import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { Domain } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { record as recordOf } from "../lib/record";
import { fieldValue } from "../schema/field";
import type { Batch, RunRequest } from "./batch";
import { Bases, type Prepared, type RecordField, type Seen } from "./bases";
import type { Installation } from "./installation";
import type { Lineages } from "./lineage";
import type { Marks } from "./marks";
import { type Placements, unplaced } from "./query";
import { Scan, type Step } from "./scan";
import { Settle } from "./settle";
import { Transport } from "./transport";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Walk } from "../../../../docs/spec/fields/log.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;
type Pushed = Batch["records"][number];
type Walked = { at: number; fields: RecordField[]; inserting: string[] };

/** A record prepared to run with the records after it: the view its walk answered and the rows
 * and fields it names. */
interface Ready {
  seen: Prepared["seen"];
  names: readonly string[];
  prior: ReadonlyMap<string, number>;
  fields: RecordField[];
  inserting: string[];
  head: boolean;
}

/** The records of one push call prepared ahead to run together ({@link RunsLaw}), the rows they
 * read and the leaves their chained fields left. */
export class Plan {
  /** {@link RunsLaw} */
  static readonly #RUN = 3;
  readonly prepared = new Map<number, Ready>();
  readonly gathered = new Map<string, RunRequest["rows"][number]>();
  readonly leaves = new Map<string, { value: Value | undefined; at: number }>();
  readonly #missing = new Set<string>();
  readonly #scan = new Scan();

  constructor(
    private readonly ctx: Ctx,
    private readonly guarded: Ctx,
    private readonly installation: Installation,
    private readonly request: Batch,
    private readonly writer: ArrayBuffer,
    private readonly marks: Marks,
    private readonly lineages: Lineages,
    private readonly written: ReadonlyMap<string, unknown>,
    private readonly tails: ReadonlyMap<string, Handed>,
  ) {}

  chained(index: number): string[] {
    return (this.prepared.get(index)?.seen ?? []).flatMap(({ field, view }) => {
      const seen: Seen = view;
      return seen.chained === true ? [field] : [];
    });
  }

  stale(index: number, from: number): boolean {
    const entry = this.prepared.get(index);
    if (entry === undefined) return false;
    if (entry.names.some((name) => this.written.has(name))) return true;
    return this.chained(index).some((field) => {
      const prior = entry.prior.get(field);
      return prior !== undefined && prior < from && this.leaves.get(field)?.at !== prior;
    });
  }

  /** {@link Walk}: a kept view's record that begins a run is walked again alone, for the
   * render and the tail only a walk's first record is answered. */
  async headed(at: number, room: number): Promise<void> {
    const entry = this.prepared.get(at);
    if (entry === undefined || entry.head || room - Plan.#RUN < 2) return;
    const { views, ended } = await this.#viewed(
      [{ at, fields: entry.fields, inserting: entry.inserting }],
      (row) => this.gathered.get(`${row.table}\u0000${row.rowId}`)?.row ?? null,
    );
    const view = views[0];
    Transport.why("prepare", at, 1, "headed", views.length, ended ?? "end");
    if (view === undefined) this.prepared.delete(at);
    else this.prepared.set(at, { ...entry, seen: view.seen, prior: new Map(), head: true });
  }

  async prepare(from: number, room: number, through: number): Promise<void> {
    const { request, lineages } = this;
    const module = Transport.module(request.records[from]?.functionName ?? "");
    const key = ({ table, rowId }: { table: string; rowId: string }): string =>
      `${table}\u0000${rowId}`;
    const inserted = new Set<string>();
    const scanned = await this.#scan.take(
      from,
      request.records.length,
      async (at): Promise<Step<Walked>> => {
        if (room - Plan.#RUN < 2) return { stop: "room" };
        const pushed = request.records[at];
        if (pushed === undefined) return { stop: "none" };
        const unrun =
          Transport.module(pushed.functionName) !== module
            ? "module"
            : Plan.#unrun(pushed, through, lineages, this.installation.manifest);
        if (unrun !== undefined) return { stop: unrun };
        const rows = [...pushed.fields, ...(pushed.held ?? [])].map(({ rowId }) => rowId);
        if (lineages.names([pushed.args, rows], inserted)) return { stop: "inserted" };
        const bindings = await lineages.bindFields(pushed.fields);
        let fields: RecordField[];
        try {
          fields = Bases.named(bindings);
        } catch (error) {
          if (error instanceof ConvexError) return { stop: "forged" };
          throw error;
        }
        if (fields.some((row) => this.written.has(key(row)))) return { stop: "written" };
        if (fields.some((row) => this.#missing.has(key(row)))) return { stop: "missing" };
        const inserting = pushed.inserts.flatMap(({ localId }) =>
          localId === undefined ? [] : [localId],
        );
        for (const id of inserting) inserted.add(id);
        return { entry: { at, fields, inserting } };
      },
    );
    const { stop } = scanned;
    let run = scanned.run;
    if (run.length < 2) {
      this.#scan.barren(from + run.length);
      Transport.why("prepare", from, run.length, "short", stop);
      return;
    }
    const named = [
      ...new Map(
        run.flatMap(({ at, fields }) =>
          [...fields, ...(request.records[at]?.held ?? [])].map(
            ({ table, rowId }) => [key({ table, rowId }), { table, rowId }] as const,
          ),
        ),
      ).values(),
    ];
    const { rows: read, at: snapshot } = await this.guarded.runQuery(
      Settle.ROWS,
      { rows: named.map(({ table, rowId }) => ({ table, id: rowId })) },
      { useStaleSnapshot: true },
    );
    if (snapshot !== this.ctx.meta.getSnapshotTs()) {
      this.#scan.barren(from + run.length);
      Transport.why("prepare", from, run.length, "snapshot");
      return;
    }
    const rows = new Map(named.map((row, at) => [key(row), read[at] ?? null]));
    for (const [held, row] of rows) if (row === null) this.#missing.add(held);
    const absent = run.findIndex((entry) =>
      entry.fields.some((row) => this.#missing.has(key(row))),
    );
    if (absent !== -1) run = run.slice(0, absent);
    if (run.length < 2) {
      this.#scan.barren(from + run.length + 1);
      Transport.why("prepare", from, run.length, "null");
      return;
    }
    const walked: typeof run = [];
    for (const entry of run) {
      if (entry.fields.some(({ row }) => row === undefined)) break;
      walked.push(entry);
    }
    if (walked.length < 2) {
      this.#scan.barren(from + run.length);
      Transport.why("prepare", from, run.length, "unwritten");
      return;
    }
    const { views, ended } = await this.#viewed(walked, (row) => rows.get(key(row)) ?? null);
    Transport.why("prepare", from, run.length, "viewed", views.length, ended ?? stop);
    if (views.length < 2) {
      this.#scan.barren(from + views.length + 1);
      return;
    }
    this.prepared.clear();
    const last = new Map<string, number>();
    for (const [k, { at, fields }] of walked.slice(0, views.length).entries()) {
      for (const { table, rowId } of [...fields, ...(request.records[at]?.held ?? [])])
        this.gathered.set(key({ table, rowId }), {
          table,
          rowId,
          row: rows.get(key({ table, rowId })) ?? null,
        });
      const prior = new Map<string, number>();
      for (const { ref } of fields) {
        const before = last.get(ref);
        if (before !== undefined) prior.set(ref, before);
        last.set(ref, at);
      }
      this.prepared.set(at, {
        seen: views[k]?.seen ?? [],
        names: fields.map(key),
        prior,
        fields,
        inserting: walked[k]?.inserting ?? [],
        head: k === 0,
      });
    }
  }

  async #viewed(
    walked: readonly Walked[],
    stored: (row: { table: string; rowId: string }) => GenericDocument | null,
  ): Promise<{ views: { at: number; seen: Prepared["seen"] }[]; ended?: string }> {
    const { component, kinds } = this.installation;
    const slots = new Map<string, number>();
    const asked: { field: string; kind: unknown; digest: string; tail?: Tailed }[] = [];
    for (const entry of walked)
      for (const { table, rowId, field, ref } of entry.fields) {
        if (slots.has(ref)) continue;
        slots.set(ref, asked.length);
        const tail = this.tails.get(ref)?.wire;
        const value = fieldValue(stored({ table, rowId }) ?? {}, field);
        asked.push({
          field: ref,
          kind: kinds.get(table)?.get(field),
          digest: hashValue(Domain.PLAIN, value ?? null),
          ...(tail === undefined ? {} : { tail }),
        });
      }
    const walking = this.marks.now();
    const walk = await this.guarded.runQuery(
      component.fields.walk,
      {
        writer: this.writer,
        at: this.ctx.meta.getSnapshotTs(),
        inserting: walked.flatMap(({ inserting }) => inserting),
        fields: asked,
        records: walked.map(({ at, fields }) => {
          const pushed = this.request.records[at];
          return {
            counter: pushed?.counter ?? 0,
            clock: pushed?.clock ?? 0,
            minted: pushed?.minted ?? 0,
            seq: at + 1,
            rows: fields.map(({ ref, row }) => ({
              field: slots.get(ref) ?? 0,
              row: row ?? new ArrayBuffer(0),
            })),
          };
        }),
      },
      { useStaleSnapshot: true },
    );
    this.marks.add("walk", walking);
    const views: { at: number; seen: Prepared["seen"] }[] = [];
    for (const [k, cuts] of walk.records.entries()) {
      const entry = walked[k];
      if (entry === undefined) break;
      views.push({
        at: entry.at,
        seen: entry.fields.map(({ ref }, j) => {
          const cut = cuts[j];
          return {
            field: ref,
            view: {
              tail: cut?.tail ?? new Handed().wire,
              started: true,
              cuts: cut?.step ?? [],
              through: cut?.own ?? [],
              ...(cut?.chained === true ? { chained: true } : {}),
              ...(cut?.rendered === undefined ? {} : { rendered: cut.rendered }),
              full: false,
              unstated: false,
              lagged: false,
              below: false,
              ...(cut?.named === undefined ? {} : { named: cut.named }),
              ...(k === 0 && j === 0 ? { read: walk.read } : {}),
            },
          };
        }),
      });
    }
    return { views, ...(walk.ended === undefined ? {} : { ended: walk.ended }) };
  }

  /** {@link RunsLaw} */
  static #unrun(
    this: void,
    pushed: Pushed,
    through: number,
    lineages: Lineages,
    manifest: Placements | undefined,
  ): string | undefined {
    if (pushed.counter <= through) return "answered";
    if (unplaced(manifest, pushed.functionName, "mutation") !== undefined) return "unplaced";
    if (Object.hasOwn(recordOf(pushed.args) ?? {}, Transport.FIELD)) return "reserved";
    if (pushed.oversize !== undefined) return "oversize";
    if (pushed.failed !== undefined) return "failed";
    if (pushed.files.length > 0) return "files";
    if (lineages.stray(pushed.fields) !== undefined) return "stray";
    if (lineages.asked([pushed.args, pushed.fields.map(({ rowId }) => rowId)], []) !== 0)
      return "asked";
    return undefined;
  }
}
