import { ConvexError, type Value } from "convex/values";
import {
  internalMutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type TransactionMetrics,
} from "convex/server";

import { Meter, type Opened } from "../component/meter";
import type { Refused } from "../component/sequenced/answers";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { validateJson } from "../client/validate";
import { EmbeddedDefinitionError, hostedError, redacted } from "../lib/error";
import type { Usage } from "../lib/limit";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Cuts } from "../component/sequenced/cut";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { fieldValue } from "../schema/field";
import { Marks } from "./marks";
import { Lineage } from "../component/sequenced/lineage";
import {
  type Pending,
  type Ran,
  ranValidator,
  type Replayed,
  type RunRequest,
  runValidator,
  type Wrote,
} from "./batch";
import type { Seen } from "./bases";
import { type Logging, type Logs, Mutation } from "./mutation";
import { Transport } from "./transport";
import type { Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Turn } from "../../../../docs/spec/fields/merge.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link RunsLaw} */
export class Runs {
  constructor(
    private readonly ctx: Ctx,
    private readonly replaying: ReadonlyMap<string, Mutation>,
  ) {}

  static of(
    this: void,
    app: Readonly<Record<string, unknown>>,
    module: string,
  ): RegisteredMutation<"internal", Record<string, unknown>, unknown> {
    if (Object.hasOwn(app, Transport.RUN))
      throw new EmbeddedDefinitionError(`${module}:${Transport.RUN} is reserved.`);
    const replaying = new Map(
      Object.entries(app).flatMap(([name, value]) => {
        const held =
          (typeof value === "function" || (typeof value === "object" && value !== null)) &&
          Transport.REPLAY in value
            ? value[Transport.REPLAY]
            : undefined;
        return held instanceof Mutation
          ? [[name === "default" ? module : `${module}:${name}`, held] as const]
          : [];
      }),
    );
    return internalMutationGeneric({
      args: { [Transport.FIELD]: runValidator },
      returns: ranValidator,
      handler: async (ctx: Ctx, { [Transport.FIELD]: run }: { [Transport.FIELD]: RunRequest }) =>
        await new Runs(ctx, replaying).run(run),
    });
  }

  async run({ records, tails, rows, ...common }: RunRequest): Promise<Ran> {
    const opened: Opened = { count: 1, room: common.room };
    const guarded = Meter.guard(this.ctx, opened);
    const meter = new Meter(this.ctx);
    const answers: Replayed[] = [];
    const pending: Pending[] = [];
    let { named, numbers, unmetered } = common;
    const written = new Set(common.written.map((row) => Runs.#key(row)));
    const woken = new Map(common.woken.map(({ field, job }) => [field, job]));
    let owed: Partial<Usage> = {};
    const reserved = new Set<string>();
    const answered = { bytes: 0, largest: 0 };
    const count = (replayed: Replayed): void => {
      const bytes = DocumentSize.value(replayed);
      answered.bytes += bytes;
      answered.largest = Math.max(answered.largest, bytes);
    };
    let ended: Ran["ended"];
    let refused: Ran["refused"];
    const first =
      records[0] === undefined ? undefined : this.replaying.get(records[0].functionName);
    const handed = new Map(tails.map(({ field, tail }) => [field, new Handed(tail)]));
    const read = new Map(rows.map((held) => [Runs.#key(held), held]));
    const hand = (logged: readonly { field: string; tail: Tailed }[]): void => {
      for (const { field, tail } of logged)
        handed.set(field, (handed.get(field) ?? new Handed()).merge(tail));
    };
    const log = async (record?: Logging): Promise<Logs> => {
      const held = pending.splice(0);
      const pushed = [
        ...held.map(({ deferred }) => deferred.push),
        ...(record === undefined ? [] : [record]),
      ];
      if (pushed.length === 0 || first === undefined) return { handed };
      Transport.why("log", held.length, record === undefined ? "deferred" : "rendering");
      const pushing = marks.now();
      const { records: logged, spent } = await guarded.runMutation(
        first.installation.component.fields.push,
        { ...Mutation.pushing(pushed), ...(marks.on ? { marked: true } : {}) },
      );
      marks.add("push", pushing);
      marks.merge(spent, "push");
      for (const [at, deferred] of held.entries()) {
        const replayed = Mutation.logged(deferred, logged[at] ?? Runs.#fewer());
        answered.largest = Math.max(answered.largest, DocumentSize.value(replayed));
        answers.push(replayed);
        hand(replayed.tails);
      }
      const answer = record === undefined ? undefined : logged[held.length];
      return { handed, ...(answer === undefined ? {} : { logged: answer }) };
    };
    const chain = new Map<string, Value | undefined>();
    const shown = new Map<string, Value>();
    const marks = new Marks();
    const began = marks.now();
    let ran = 0;
    for (const [at, record] of records.entries()) {
      const target = this.replaying.get(record.functionName);
      if (target === undefined)
        throw hostedError(
          "EMBEDDED_INVARIANT",
          `a run names ${record.functionName} outside its module`,
        );
      const metered = marks.now();
      const metrics = await meter.metrics();
      marks.add("meter", metered);
      if (at > 0 && Meter.short(metrics, Meter.plus(record.need, owed)) !== undefined) {
        ended = { at, why: "line" };
        break;
      }
      if (at > 0 && answered.bytes + answered.largest > common.bytes) {
        ended = { at, why: "bytes" };
        break;
      }
      const before = Runs.#writes(metrics);
      const refs = record.pushed.fields.map(({ table, rowId, field }) =>
        Lineage.ref(table, rowId, field),
      );
      const own = record.pushed.fields.map((field) => read.get(Runs.#key(field)));
      const holds = (record.pushed.held ?? []).map((held) => read.get(Runs.#key(held)));
      const from = record.seen.flatMap(({ field, view }, j) => {
        const seen: Seen = view;
        if (seen.chained !== true) return [];
        if (!chain.has(field)) {
          const row: Value | undefined = own[j]?.row;
          const name = record.pushed.fields[j]?.field;
          chain.set(
            field,
            name === undefined || typeof row !== "object" || row === null
              ? undefined
              : fieldValue(row, name),
          );
        }
        return [{ field, value: chain.get(field) }];
      });
      const heads = record.heads?.map((head) => {
        const held = `${Runs.#key(head)}\u0000${head.name}`;
        const read = head.read === undefined ? shown.get(held) : head.read;
        if (read === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a run's held field unread");
        shown.set(held, head.expected);
        return { ...head, read };
      });
      try {
        const validating = marks.now();
        validateJson(record.args, target.args, "args", {
          holds: (table, id) => this.ctx.db.normalizeId(table, id) !== null,
        });
        marks.add("validate", validating);
        const replaying = marks.now();
        const replayed = await target.replay(
          Transport.ctx(Meter.guard(this.ctx, opened), "public", record.functionName),
          record.functionName,
          record.args,
          {
            ...common,
            written,
            woken,
            named,
            numbers,
            unmetered,
            seq: record.seq,
            pushed: record.pushed,
            ...(heads === undefined ? {} : { heads }),
            tails: refs.flatMap((field) => {
              const tail = handed.get(field);
              return tail === undefined ? [] : [{ field, tail: tail.wire }];
            }),
            run: {
              seen: record.seen,
              rows: [
                ...new Set(
                  [...own, ...holds].flatMap((held) => (held === undefined ? [] : [held])),
                ),
              ],
              from,
              behind: pending.length > 0,
              defers: true,
            },
          },
          opened,
          log,
          marks,
        );
        marks.add("replay", replaying);
        ran += 1;
        for (const { field, view } of record.seen) {
          const seen: Seen = view;
          if (seen.chained !== true) continue;
          const held = from.find((entry) => entry.field === field)?.value;
          chain.set(field, Cuts.apply(Cuts.apply(held, seen.cuts), seen.through ?? []));
        }
        for (const row of replayed.written) written.add(Runs.#key(row));
        for (const { field, job } of "deferred" in replayed
          ? replayed.deferred.woken
          : replayed.woken)
          woken.set(field, job);
        named = replayed.named;
        numbers = replayed.numbers;
        unmetered = Meter.more(unmetered, replayed.unmetered);
        const replaced = Runs.#replaced(replayed.heads);
        if ("deferred" in replayed) {
          pending.push(replayed);
          owed = Meter.plus(
            owed,
            refs.every((ref) => reserved.has(ref))
              ? { ...record.rows, databaseQueries: 0 }
              : record.rows,
          );
          for (const ref of refs) reserved.add(ref);
          answered.bytes += DocumentSize.value(replayed.rows);
          if (replaced && at + 1 < records.length) {
            ended = { at: at + 1, why: "replaced" };
            break;
          }
          continue;
        }
        count(replayed);
        answers.push(replayed);
        if (at + 1 < records.length) ended = { at: at + 1, why: "rendered" };
        break;
      } catch (error) {
        const limit = await Runs.limit(meter, error);
        const refusal = await Runs.refusal(this.ctx, error, limit);
        const after = Runs.#writes(await meter.metrics());
        Transport.why("thrown", at, after === before ? "unwritten" : "written");
        if (after !== before)
          throw new ConvexError({
            [Transport.RUN]: { at, error: refusal, ...(limit === undefined ? {} : { limit }) },
          });
        refused = { at, error: refusal, ...(limit === undefined ? {} : { limit }) };
        break;
      }
    }
    await log();
    marks.add("run", began);
    marks.line("timed", "run", ran);
    return {
      answers,
      contexts: opened.count,
      ...(ended === undefined ? {} : { ended }),
      ...(refused === undefined ? {} : { refused }),
    };
  }

  static #key(this: void, { table, rowId }: { table: string; rowId: string }): string {
    return `${table}\u0000${rowId}`;
  }

  /** Whether a record's handler left a held field other than as its record's ops would: the
   * deployment replaces it and the run ends after it, for the records after it were prepared on
   * the field as its ops left it; the call prepares them again ({@link Turn}). */
  static #replaced(this: void, wrote: readonly Wrote[] | undefined): boolean {
    return (wrote ?? []).some(({ written }) => written !== undefined);
  }

  static #writes(this: void, metrics: TransactionMetrics): number {
    return (
      metrics.documentsWritten.used +
      metrics.bytesWritten.used +
      metrics.functionsScheduled.used +
      metrics.scheduledFunctionArgsBytes.used +
      metrics.filesWritten.used +
      metrics.fileWriteBytes.used
    );
  }

  static failed(this: void, error: unknown): Ran["refused"] {
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    const failed = recordOf(data?.[Transport.RUN]);
    const refusal = recordOf(failed?.error);
    if (typeof failed?.at !== "number" || refusal === undefined) return undefined;
    const reason = typeof refusal.reason === "string" ? refusal.reason : "";
    const limit = typeof failed.limit === "string" ? failed.limit : undefined;
    return {
      at: failed.at,
      error:
        refusal.code === "EMBEDDED_INADMISSIBLE"
          ? Runs.limited(reason)
          : {
              code: "EMBEDDED_REJECTED",
              reason,
              ...("data" in refusal ? { data: refusal.data } : {}),
            },
      ...(limit === undefined ? {} : { limit }),
    };
  }

  /** The Convex limit a record's run crossed, by Convex's text or the component's compile. */
  static async limit(this: void, meter: Meter, error: unknown): Promise<string | undefined> {
    const crossed = (await meter.refuse(error))?.data.message;
    if (crossed !== undefined) return crossed;
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
      ? typeof data.message === "string"
        ? data.message
        : "limitExceeded"
      : undefined;
  }

  /** A refusal `limitExceeded` for `reason`. */
  static limited(this: void, reason: string): Refused {
    return {
      code: "EMBEDDED_INADMISSIBLE",
      refusal: "limitExceeded",
      reason: Runs.bounded(reason),
    };
  }

  /** Why a refused record wrote nothing, as its device and a resend read it. */
  static async refusal(
    this: void,
    ctx: Pick<Ctx, "meta">,
    error: unknown,
    limit: string | undefined,
  ): Promise<Refused> {
    if (limit !== undefined) return Runs.limited(limit);
    const { requestId } = await ctx.meta.getRequestMetadata();
    const disclosed = redacted(error, requestId);
    return {
      code: "EMBEDDED_REJECTED",
      reason: Runs.bounded(disclosed.message),
      ...("data" in disclosed ? { data: disclosed.data } : {}),
    };
  }

  static bounded(this: void, reason: string): string {
    return Array.from(reason).slice(0, WIRE_REASON_CHARS).join("");
  }

  static #fewer(this: void): never {
    throw hostedError("EMBEDDED_INVARIANT", "a run's field push answered fewer records");
  }
}
