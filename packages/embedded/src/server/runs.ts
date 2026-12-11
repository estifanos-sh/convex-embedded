import { ConvexError, v } from "convex/values";
import {
  internalMutationGeneric,
  type GenericDataModel,
  type GenericMutationCtx,
  type RegisteredMutation,
  type TransactionMetrics,
} from "convex/server";

import { Loads } from "../component/loads";
import { Meter, type Opened } from "../component/meter";
import type { Refused } from "../component/sequenced/answers";
import { WIRE_REASON_CHARS } from "../contract/generated";
import { validateJson } from "../client/validate";
import { EmbeddedDefinitionError, hostedError, redacted } from "../lib/error";
import type { Usage } from "../lib/limit";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Paged } from "./paged";
import { Handed } from "../component/sequenced/handed";
import type { Tailed } from "../component/sequenced/tail";
import { Bases } from "./bases";
import { Chain } from "./chain";
import { Marks } from "./marks";
import { Lineage, type Named } from "../component/sequenced/lineage";
import { Lineages } from "./lineage";
import {
  type Postponed,
  type Ran,
  ranValidator,
  type Replayed,
  type RunRequest,
  runValidator,
} from "./batch";
import { Crossed } from "./crossed";
import { Carry } from "./carry";
import type { HeadsAnswer } from "../component/chunked/heads";
import { Inserts } from "./inserts";
import { Mutation } from "./mutation";
import { Overtaken } from "./overtaken";
import { type LogEntry, type Logs, Replays } from "./replays";
import { Transport } from "./transport";
import { Push } from "../component/chunked/push";
import { Unpushed } from "../component/chunked/unpushed";
import type {
  Runs as RunsLaw,
  Transport as ReplayTransport,
} from "../../../../docs/spec/mutations/replay.yaml";
import type { Cut, Turn } from "../../../../docs/spec/fields/merge.yaml";
import type { Respelled } from "../../../../docs/spec/fields/lineage.yaml";
import type { Deferred, Fence, Hosted, Walk } from "../../../../docs/spec/fields/log.yaml";
import type { Replay } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link RunsLaw} */
export class Runs {
  constructor(
    private readonly ctx: Ctx,
    private readonly replaying: ReadonlyMap<string, Replays>,
  ) {}

  /** The module's shared run of a call's records, its transport ({@link ReplayTransport}). */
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
          Transport.KEY in value
            ? value[Transport.KEY]
            : undefined;
        return held instanceof Mutation && Transport.visibility(value) === "public"
          ? [[name === "default" ? module : `${module}:${name}`, new Replays(held, true)] as const]
          : [];
      }),
    );
    return internalMutationGeneric({
      get args() {
        return { [Transport.FIELD]: v.any() };
      },
      handler: async (ctx: Ctx, { [Transport.FIELD]: run }: Record<string, unknown>) =>
        Crossed.encode(
          ranValidator(),
          await new Runs(ctx, replaying).run(Crossed.decode(runValidator(), run)),
        ),
    });
  }

  async run({
    records,
    tails,
    rows,
    chain: carried,
    first: lone,
    ...common
  }: RunRequest): Promise<Ran> {
    const { room } = common;
    const opened: Opened = {
      count: 1,
      state: { kind: "open" },
      ...(lone === true || room === undefined ? {} : { room }),
    };
    const first =
      records[0] === undefined ? undefined : this.replaying.get(records[0].functionName);
    const settles =
      first === undefined
        ? []
        : [first.installation.component.fields.push, first.installation.component.fields.rendered];
    const loads = first?.installation.loads ?? Loads.NONE;
    const guarded = Meter.guard(this.ctx, loads, opened, settles);
    const meter = new Meter(this.ctx);
    const answers: Replayed[] = [];
    const pending: Postponed[] = [];
    let { named, numbers, unmetered, admission } = common;
    const load = first === undefined ? {} : loads.of(first.installation.component.fields.push);
    /** {@link Replay}: the fences the log of the records the run defers inserts ({@link Fence}). */
    let fences: Partial<Usage> = {};
    /** {@link Replay}: what the run's log of `records` records spends, which it makes last, with
     * the fences of the records it deferred. */
    const logging = (records: number): Partial<Usage> =>
      Meter.plus(
        Meter.log(
          load,
          admission === undefined ? Meter.admits(common.epoch === null) : {},
          records,
        ),
        fences,
      );
    const written = new Set(common.written.map((row) => Runs.#key(row)));
    const logs = new Set(common.holds);
    const woken = new Map(common.woken.map(({ field, job }) => [field, job]));
    let owed: Partial<Usage> = {};
    const reserved = new Set<string>();
    const rendered = new Set<string>();
    const unshown = new Set(
      tails.flatMap(({ field, tail }) => (Runs.#refuses(tail) ? [field] : [])),
    );
    let costliest = 0;
    const answered = { bytes: 0, largest: 0 };
    const count = (replayed: Replayed): void => {
      const bytes = DocumentSize.value(replayed);
      answered.bytes += bytes;
      answered.largest = Math.max(answered.largest, bytes);
    };
    let ended: Ran["ended"];
    let refused: Ran["refused"];
    const handed = new Map(tails.map(({ field, tail }) => [field, new Handed(tail)]));
    const read = new Map(rows.map((held) => [Runs.#key(held), held]));
    const carry =
      common.held === undefined || first === undefined
        ? undefined
        : new Carry(this.ctx, first.installation, common.held, common.identity, common.born ?? []);
    let heads: HeadsAnswer | undefined;
    const taken = new Map<string, string>();
    /** {@link Runs}: the rows the run's records inserted, by the id their devices minted, which a
     * later record of the run naming one in its arguments is handed whatever ran between. */
    const inserted = new Map<string, Named>();
    /** {@link Runs}: the ids an earlier record of the run minted for an insert its run did not
     * make, which only a lookup its record's room does not hold binds. */
    const untaken = new Set<string>();
    const hand = (logged: readonly { field: string; tail: Tailed }[]): void => {
      for (const { field, tail } of logged) {
        handed.set(field, (handed.get(field) ?? new Handed()).merge(tail));
        if (Runs.#refuses(tail)) unshown.add(field);
      }
    };
    const log = async (record?: LogEntry): Promise<Logs> => {
      const held = pending.splice(0);
      fences = {};
      const pushed = [
        ...held.map(({ deferred }) => deferred.push),
        ...(record === undefined ? [] : [record]),
      ];
      const carried =
        (record === undefined || last) && carry?.carried === true
          ? carry.take({ bytesWritten: 0, documentsWritten: 0 })
          : undefined;
      if ((pushed.length === 0 && carried === undefined) || first === undefined) return { handed };
      Transport.why("log", held.length, record === undefined ? "deferred" : "rendering");
      const pushing = marks.now();
      const {
        records: logged,
        spent,
        heads: judged,
      } = await guarded.runMutation(first.installation.component.fields.push, {
        ...Replays.pushing(pushed),
        ...(admission === undefined ? {} : { admission }),
        ...(carried === undefined ? {} : { heads: carried }),
      });
      if (judged !== undefined) heads = judged;
      if (judged !== undefined && record === undefined) await carry?.enter(judged);
      admission = logged.at(-1)?.admission ?? admission;
      marks.add("push", pushing);
      marks.merge(spent, "push");
      for (const [at, deferred] of held.entries()) {
        const replayed = Replays.logged(deferred, logged[at] ?? Runs.#fewer());
        answered.largest = Math.max(answered.largest, DocumentSize.value(replayed));
        answers.push(replayed);
        hand(replayed.tails);
      }
      const answer = record === undefined ? undefined : logged[held.length];
      return {
        handed,
        ...(answer === undefined ? {} : { logged: answer }),
        ...(judged === undefined ? {} : { heads: judged }),
      };
    };
    const chain = new Chain(carried);
    const marks = new Marks();
    const began = marks.now();
    let ran = 0;
    /** The record replaying is the run's last, whose push carries the run's held fields. */
    let last = false;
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
      if (
        at > 0 &&
        Meter.short(
          metrics,
          Meter.plus(Meter.plus(record.need, owed), logging(pending.length + 1)),
        ) !== undefined
      ) {
        ended = { at, why: "line" };
        break;
      }
      if (at > 0 && answered.bytes + answered.largest > common.bytes) {
        ended = { at, why: "bytes" };
        break;
      }
      if (at > 0 && room !== undefined) {
        if (opened.count >= room || opened.count + costliest > room) {
          ended = { at, why: "room" };
          break;
        }
        opened.room = room;
      }
      if (
        untaken.size > 0 &&
        new Lineages(this.ctx, target.installation).names(
          [record.args, record.pushed.fields.map(({ rowId }) => rowId)],
          untaken,
        )
      ) {
        ended = { at, why: "untaken" };
        break;
      }
      const before = Runs.#writes(metrics);
      const opening = opened.count;
      const viewing = [
        ...record.pushed.fields,
        ...Bases.beside(target.installation, record.pushed.fields),
      ];
      const refs = record.pushed.fields.map(({ table, rowId, field }) =>
        Lineage.ref(table, rowId, field),
      );
      const own = record.pushed.fields.map((field) => read.get(Runs.#key(field)));
      const holds = (record.pushed.held ?? []).map((held) => read.get(Runs.#key(held)));
      const from = chain.bases(
        record,
        viewing.map((viewed) => ({ ...viewed, row: read.get(Runs.#key(viewed))?.row })),
      );
      try {
        const validating = marks.now();
        const ids = new Lineages(this.ctx, target.installation);
        ids.hand([], numbers);
        validateJson(record.args, target.args, "args", ids);
        numbers = ids.numbers;
        const behind = ids.pairs(record.args, inserted);
        marks.add("validate", validating);
        const replaying = marks.now();
        last = at === records.length - 1;
        const replayed = await target.replay(
          Transport.ctx(
            Meter.guard(this.ctx, target.installation.loads, opened, settles),
            "public",
            record.functionName,
          ),
          record.functionName,
          record.args,
          {
            ...common,
            written,
            holds: logs,
            woken,
            named: behind.length === 0 ? named : [...named, ...behind],
            numbers,
            unmetered,
            seq: record.seq,
            pushed: record.pushed,
            ...(record.argued === undefined ? {} : { argued: record.argued }),
            ...(record.shown === undefined ? {} : { shown: record.shown }),
            tails: viewing.flatMap(({ table, rowId, field: name }) => {
              const field = Lineage.ref(table, rowId, name);
              const tail = handed.get(field);
              return tail === undefined ? [] : [{ field, tail: tail.wire }];
            }),
            run: {
              ...(record.seen === undefined
                ? {}
                : { seen: Runs.#taken(record.seen, rendered, unshown) }),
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
          logging(pending.length + 1),
          log,
          marks,
          carry,
          taken,
        );
        marks.add("replay", replaying);
        costliest = Math.max(costliest, opened.count - opening);
        ran += 1;
        chain.step(record, from);
        for (const { table, rowId, name } of record.pushed.held ?? [])
          logs.add(Lineage.ref(table, rowId, name));
        const took = Inserts.taken(
          record.pushed.inserts,
          ("deferred" in replayed ? replayed.deferred.push.effects : replayed.effects)?.inserts ??
            "",
        );
        for (const row of replayed.written) written.add(Runs.#key(row));
        for (const { table, id } of took) written.add(`${table}\u0000${id}`);
        for (const { field, job } of "deferred" in replayed
          ? replayed.deferred.woken
          : replayed.woken)
          woken.set(field, job);
        named = [
          ...replayed.named,
          ...took.map(({ table, id, localId }) => ({ table, id, lineage: localId })),
        ];
        for (const { table, id, localId } of took) {
          taken.set(id, localId);
          inserted.set(localId, { table, id, lineage: localId });
        }
        const made = new Set(took.map(({ localId }) => localId));
        for (const id of Inserts.minted(record.pushed.inserts)) if (!made.has(id)) untaken.add(id);
        numbers = replayed.numbers;
        unmetered = Meter.more(unmetered, replayed.unmetered);
        if ("deferred" in replayed) {
          pending.push(replayed);
          fences = Meter.plus(
            fences,
            Meter.fences(Paged.decode(replayed.deferred.push.bump).length),
          );
          owed = Meter.plus(
            owed,
            refs.every((ref) => reserved.has(ref))
              ? { ...record.rows, databaseQueries: 0 }
              : record.rows,
          );
          for (const ref of refs) {
            reserved.add(ref);
            rendered.delete(ref);
          }
          for (const { field, refused: none } of replayed.deferred.push.fields)
            if (none === true) unshown.add(field);
          answered.bytes +=
            DocumentSize.value(replayed.rows) + DocumentSize.value(replayed.same ?? []);
        } else {
          const { hosted = [], ...answer } = replayed;
          count(answer);
          answers.push(answer);
          hand(replayed.tails);
          for (const ref of refs)
            if (Runs.#shown(replayed.tails, ref, record.seq)) rendered.add(ref);
            else unshown.add(ref);
          if (Runs.#restored(records.slice(at + 1), refs)) {
            ended = { at: at + 1, why: "rendered" };
            break;
          }
          if (Runs.#hosted(records.slice(at + 1), hosted)) {
            ended = { at: at + 1, why: "hosted" };
            break;
          }
        }
        if (
          Runs.#replaced(replayed) &&
          records.slice(at + 1).some(({ seen }) => seen !== undefined)
        ) {
          ended = { at: at + 1, why: "replaced" };
          break;
        }
      } catch (error) {
        if (Overtaken.decode(error) !== undefined) throw Overtaken.encode(at);
        if (Unpushed.decode(error) !== undefined || Push.rekeyed(error) || Push.unread(error))
          throw error;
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
    // The last push is the run's, not a record's: a record that spent the room still logs, or the run fails whole.
    delete opened.room;
    // Each record's run held the log back past its handler: one whose handler read past it is the
    // record the run fails at, its call running those before it again.
    const short =
      pending.length === 0
        ? undefined
        : Meter.short(await meter.metrics(), logging(pending.length));
    if (short !== undefined)
      throw new ConvexError({
        [Transport.RUN]: { at: refused?.at ?? ran - 1, error: Runs.limited(short), limit: short },
      });
    await log();
    const spent = marks.record;
    marks.add("run", began);
    marks.line("timed", "run", ran);
    return {
      answers: answers.map((answer, k) =>
        Replays.carried(answer, (records[k]?.seq ?? 0) - 1, heads),
      ),
      contexts: opened.count,
      spent,
      ...(ended === undefined ? {} : { ended }),
      ...(refused === undefined ? {} : { refused }),
    };
  }

  static #key(this: void, { table, rowId }: { table: string; rowId: string }): string {
    return `${table}\u0000${rowId}`;
  }

  /** Whether a record left a field other than as its ops would, a held field its handler left
   * otherwise or a field whose head its push compiled: the run ends after it, for the records
   * after it were prepared on the field as its ops left it; the call prepares them again
   * ({@link Turn}). A respelled write left it as its ops would ({@link Respelled}). */
  static #replaced(this: void, replayed: Replayed | Postponed): boolean {
    return "outcome" in replayed && replayed.outcome === "head";
  }

  /** {@link Cut}: a held field a record's run wrote through the hosted path, which folds it in the
   * run's transaction ({@link Hosted}), stands past the `S` a later record of the run was prepared
   * on, so the run ends before the first record holding one, which the call prepares again on
   * what the write left. */
  static #hosted(
    this: void,
    later: readonly RunRequest["records"][number][],
    hosted: readonly { readonly field: string }[],
  ): boolean {
    if (hosted.length === 0) return false;
    const fields = new Set(hosted.map(({ field }) => field));
    return later.some(({ pushed }) => (pushed.held ?? []).some(({ field }) => fields.has(field)));
  }

  /** {@link Walk}: a field whose route is not text answers each record a view from what is shown,
   * which a later record applies to the stored value, so a render that stored `refs` leaves a
   * later record naming one of them applying the render's ops twice. */
  static #restored(
    this: void,
    later: readonly RunRequest["records"][number][],
    refs: readonly string[],
  ): boolean {
    return later.some(({ seen = [] }) =>
      seen.some(({ field, view }) => refs.includes(field) && view.chained !== true),
    );
  }

  /** {@link Walk}, {@link Deferred}: the walk renders a field's later record as if the records
   * before it on the field rendered with the ops the walk read, which holds once the record of the
   * run before it on the field rendered its row there, a render showing every row below it, and
   * no row on the field is refused, whose ops no render shows; otherwise the record views. */
  static #taken(
    this: void,
    seen: NonNullable<RunRequest["records"][number]["seen"]>,
    rendered: ReadonlySet<string>,
    unshown: ReadonlySet<string>,
  ): NonNullable<RunRequest["records"][number]["seen"]> {
    return seen.map(({ field, view }) => {
      if (view.again === undefined) return { field, view };
      const { again, ...rest } = view;
      return {
        field,
        view: rendered.has(field) && !unshown.has(field) ? { ...rest, rendered: again } : rest,
      };
    });
  }

  /** {@link Walk}: whether a record's push logged its row of `field` unrefused. */
  static #shown(
    this: void,
    tails: readonly { field: string; tail: Tailed }[],
    field: string,
    seq: number,
  ): boolean {
    return tails.some(
      (held) =>
        held.field === field &&
        held.tail.rows.some((row) => row.seq === seq && row.refused !== true),
    );
  }

  static #refuses(this: void, tail: Tailed): boolean {
    return tail.rows.some(({ refused }) => refused === true);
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
