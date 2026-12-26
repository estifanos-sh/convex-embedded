import type { TransactionMetrics } from "convex/server";
import type { Skip } from "./sequenced/skips";
import { type Infer, v } from "convex/values";
import { decodeValue } from "../runtime/context/values";

import { hostedError, movedRefused } from "../lib/error";
import { record as recordOf } from "../lib/record";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { Writer } from "../sequence/writer";
import { ReplicaName } from "./replicaname";
import { Embedded, type Written } from "../schema/embedded";
import { DocumentSize } from "../lib/size";
import { Patched } from "./chunked/patched";
import { type MutationCtx } from "./server";
import { DENIED, Keyrings } from "./keyring";
import { type AudienceHandle, MOVED, Senders } from "./senders";
import { Secret } from "./sequenced/secret";
import { Carrier, type Decision } from "./carrier";
import { Pass } from "./pass";
import { Heads, type Owes } from "./chunked/heads";
import { Folder } from "./chunked/fold";
import { ConvexStore } from "./chunked/store";
import type { Usage } from "../lib/limit";
import { Meter } from "./meter";
import type { Prepared } from "./chunked/push";
import { Paged } from "../server/paged";
import {
  admissionValidator,
  answerValidator,
  type Refused,
  type Caller,
} from "./sequenced/answers";
import { keptRows } from "./sequenced/claim";
import { Collect, type Dropped } from "./sequenced/collect";
import { Insertions } from "./sequenced/insertions";
import { Judged } from "./sequenced/judged";
import { Outcome } from "./outcome";
import { Spent } from "./spent";
import {
  Admissions,
  type Settled as SettledRow,
  type Signer,
  type Viewed,
} from "./sequenced/admissions";
import { Ancestry, type Move } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { UnitPlacement } from "./placing";
import { UnitRow } from "./unitrow";
import { Hex } from "../lib/digest";
import { Taken } from "./sequenced/taken";
import { Room as Rooms } from "./room";
import { Stamp } from "./stamp";
import { Uploads } from "./uploads";
import type { Carried } from "./carried";
import { Unfiled } from "./unfiled";
import { digest } from "./chunked/version";
import type { pushedValidator } from "./pushed";
import {
  type Deferral,
  type HandedRow,
  type HeldAnswer,
  type Judgment,
  type Unfile,
} from "../server/batch";
import {
  type CrossAnswer,
  type CrossingArgs,
  enveloped,
  type Landed,
  type Patch,
  type Pushed as Sent,
  preparedCrossing,
  type Submission,
  steppedCrossing,
} from "../server/batch";
import { Inserts } from "../server/inserts";
import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import type { Rootedness } from "./roots";
import { Runs } from "../server/runs";
import type {
  Born,
  Collected,
  Entrusted,
  Hold,
  Settled as SettledLaw,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Admitted, Held, Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type { Bound, Gap, Resend, Session } from "../../../../docs/spec/mutations/admission.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type {
  Superseded as SupersededLaw,
  Housed,
  Verified,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Reasked } from "../../../../docs/spec/fields/feeds.yaml";
import type { Line, Ranged } from "../../../../docs/spec/runtime/limits/transactions.yaml";

const loggedAnswerValidator = () =>
  v.object({
    ...answerValidator().fields,
    admission: admissionValidator(),
  });

type Pushed = Infer<ReturnType<typeof pushedValidator>>;

const unmoved = () =>
  hostedError(
    "EMBEDDED_INVALID_ARGUMENT",
    "A push states a move only with its writer's own push 0, at a counter of the writer it took over.",
  );

/** {@link Verified} */
interface Framed {
  readonly frames: Awaited<ReturnType<Rooms["admit"]>>;
  readonly at: (table: string, rowId: string) => ArrayBuffer | undefined;
  readonly placing: UnitPlacement;
  readonly rooms: Rows<string>;
  /** {@link Inserted} */
  readonly left: boolean;
}

/** {@link Verified}, {@link SupersededLaw} */
const framing = async (
  room: Rooms,
  record: Pushed,
  signer: Signer | undefined,
  claimed: Skip | undefined,
): Promise<Framed> => {
  const pushed = record.room;
  const writer = new Writer(new Uint8Array(record.writer)).hex;
  const counter = record.envelope.mutationId;
  const frames = await room.admit(
    {
      writer,
      counter,
      ...(record.moved === undefined ? {} : { moved: record.moved }),
    },
    pushed?.frames ?? [],
    signer,
  );
  const rooms = new Rows<string>();
  for (const { table, rowId, room: named } of pushed?.units ?? [])
    if (named !== undefined) rooms.set(table, rowId, named);
  const placing = new UnitPlacement(writer, counter, frames, (pushed?.frames ?? []).length);
  if (frames.length > 0)
    await room.supersede(
      frames,
      (pushed?.units ?? []).flatMap(({ table, rowId, unit, cells }) =>
        unit === "" ? cells.map((cell) => ({ table, rowId, cell })) : [],
      ),
      pushed?.plain === true,
      { writer, claimed },
    );
  return {
    frames,
    at: (table, rowId) => placing.at(rooms.get(table, rowId)),
    placing,
    rooms,
    left: frames.length < (pushed?.frames ?? []).length,
  };
};

/** {@link Housed}, {@link SupersededLaw} */
const roomed = async (
  room: Rooms,
  record: Pushed,
  { placing, rooms, left }: Framed,
): Promise<void> => {
  const pushed = record.room;
  if (pushed === undefined) return;
  const writer = new Writer(new Uint8Array(record.writer)).hex;
  if (record.outcome === "rejected" || record.outcome === "limitExceeded") {
    await room.pass(writer, pushed.claims ?? []);
    return;
  }
  const inserted = new Set(Taken.decode(record.effects?.inserts ?? ""));
  // {@link Inserted}
  const reframed = new Set(
    (left ? (pushed.units ?? []) : []).flatMap((unit) =>
      unit.inserted === true ? [unit.rowId] : [],
    ),
  );
  for (const { table, rowId, units, placed } of pushed.units ?? [])
    room.holds(table, rowId, reframed.has(rowId) ? [] : (units ?? []), placed);
  const units = (pushed.units ?? []).filter(
    ({ rowId, cells }) => cells.length > 0 || reframed.has(rowId),
  );
  const counter = record.envelope.mutationId;
  if (pushed.read !== undefined) {
    const wrote = new Cells();
    for (const { table, rowId, cells } of units)
      for (const cell of cells) wrote.add(table, rowId, cell);
    const read = new Cells();
    for (const { table, id, cell } of pushed.read) read.add(table, id, cell);
    await room.claim({ writer, counter }, pushed.claims ?? [], wrote, read, inserted);
  }
  const placed = new Rows<ReadonlySet<string>>();
  for (const { table, rowId, room: named, units: held, placed: stood } of pushed.units ?? []) {
    const plain = held?.find((each) => each.unit === "");
    const at = named === undefined ? "" : Hex.encode(new Uint8Array(UnitRow.room(named)));
    const was = stood === undefined ? "" : Hex.encode(new Uint8Array(stood));
    if (inserted.has(rowId) && !reframed.has(rowId) && plain !== undefined && at === was)
      placed.set(table, rowId, new Set(plain.cells.map(({ cell }) => cell)));
  }
  for (const unit of units)
    if (
      unit.unit !== "" ||
      !unit.cells.every((cell) => placed.get(unit.table, unit.rowId)?.has(cell) === true)
    )
      await room.render(unit, [placing.rendered(rooms.get(unit.table, unit.rowId))], unit.cells);
};

/** {@link Hold} */
const ensureDeferred = ({
  effects,
}: Pick<Infer<ReturnType<typeof pushedValidator>>, "effects">): void => {
  if ((effects?.revisions.length ?? 0) > 0)
    throw hostedError("EMBEDDED_INVARIANT", "a deferred record names a revision");
};

const logged = async (
  ctx: MutationCtx,
  args: Infer<ReturnType<typeof pushedValidator>>,
  {
    replicas,
    admissions,
    insertions,
  }: { replicas: Replicas; admissions: Admissions; insertions: Insertions },
  spent: Spent,
): Promise<
  Omit<Infer<ReturnType<typeof loggedAnswerValidator>>, "admission"> & {
    admission: SettledRow | null;
  }
> => {
  const counter = args.envelope.mutationId;
  // docs/spec/mutations/replay.yaml, Admitted
  const behind = replicas.answer();
  if (behind !== undefined) {
    const { outcome, readyThrough, clock } = behind;
    throw Unfiled.encode({
      kind: "judged",
      judgment: {
        kind: "told",
        told: { outcome, readyThrough, ...(clock === undefined ? {} : { clock }) },
      },
    });
  }
  if (!args.rendering) ensureDeferred(args);
  const writer = new Writer(new Uint8Array(args.writer));
  const inserted = await insertions.insert(
    args.envelope.inserts,
    args.effects?.inserts ?? "",
    new Set(args.filed),
    counter,
    args.root,
    args.identity,
    {
      prefix: await admissions.prefix(writer),
      minted: (await admissions.marks(writer.hex))?.minted,
    },
  );
  // docs/spec/fields/ids.yaml, Prefix
  if (inserted.kind === "refused")
    throw Unfiled.encode({
      kind: "judged",
      judgment: { kind: "refused", error: await Runs.refusal(ctx, inserted.error, undefined) },
    });
  if (inserted.through !== undefined) admissions.raise(writer.hex, "minted", inserted.through);
  const snapshot = ctx.meta.getSnapshotTs();
  /** {@link Stamped} */
  const now = Number(snapshot / 1000n);
  const settling = spent.now();
  const answered = await replicas.settle(
    args.outcome,
    args.effects,
    undefined,
    undefined,
    undefined,
    args.births,
  );
  spent.add("settle", settling);
  return {
    ...answered,
    stamp: now,
    admission: replicas.admission,
  };
};

type Ran = Submission;
type Answer = CrossAnswer["answers"][number];
type Entry = CrossingArgs["records"][number];
/** {@link Admitted} {@link Resend} {@link Born} */
type Admitted =
  | { readonly kind: "unread" }
  | { readonly kind: "asked"; readonly admissions: Admissions }
  | { readonly kind: "viewed"; readonly admissions: Admissions };
type Render = Patch["rendered"][number];
/** docs/spec/sync/push.yaml, Refused */
type Found =
  | Extract<Judgment, { kind: "refused" }>
  | { readonly kind: "stale" }
  | { readonly kind: "reseal"; readonly reseal: NonNullable<Answer["reseal"]> };

/** {@link Hold} */
interface Unflushed {
  readonly pushed: Sent;
  readonly ran: Ran;
  readonly verdicts: readonly HeldAnswer[];
  /** docs/spec/sync/push.yaml, Refused */
  readonly agreed: boolean;
}

/** docs/spec/sync/push.yaml, Refused */

/** {@link Hold}, {@link Admitted}, {@link Held}, {@link RunsLaw}, {@link Line}, {@link Sealed}, {@link Resend}, {@link Reasked} */
export class Cross {
  readonly #spent = new Spent();
  readonly #writer: ArrayBuffer;
  /** {@link Housed} */
  readonly #room: Rooms;
  /** docs/spec/fields/sealed.yaml, Audience */
  readonly #senders: Senders;
  /** {@link Shared} */
  readonly #insertions: Insertions;
  /** {@link Hold} */
  readonly #answers: Answer[] = [];
  /** {@link Admitted}, {@link Resend} */
  #admitted: Admitted = { kind: "unread" };
  #reclaimed: number | undefined;
  /** docs/spec/sync/push.yaml, Refused */
  #applied = false;
  /** {@link Snapshot} */
  readonly #snapped = new Rows<HandedRow>();
  readonly #minted = new Map<string, string>();
  /** {@link Born} */
  readonly #inserted = new Rows<true>();
  readonly #landed: Landed[] = [];
  readonly #bare = new Map<string, Landed>();
  /** {@link Hold} */
  readonly #rendered = new Cells<Render>();
  #heads: Heads | undefined;
  /** {@link Hold} */
  readonly #flushed: Ran[] = [];
  /** {@link Collected} */
  readonly #dropped = new Rows<Dropped>();
  readonly #bornRows = new Rows<Ran["born"][number]>();
  readonly #spelled = new Map<string, string>();
  /** {@link Hold} */
  #viewed: Viewed | undefined;
  /** {@link Session} */
  #caller: Caller;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly args: CrossingArgs,
  ) {
    const { caller } = args;
    this.#caller =
      args.partition === undefined || caller.kind === "unread"
        ? caller
        : { kind: "read", identity: caller.identity };
    this.#writer = ReplicaName.held(args.replicaId).writer.bytes.slice().buffer;
    for (const row of Paged.decode(args.rows)) this.#snapped.set(row.table, row.rowId, row);
    this.#room = new Rooms(ctx);
    this.#senders = new Senders(ctx);
    for (const [table, rowId, { row }] of this.#snapped.entries()) {
      const { units, room } = Embedded.decode(row);
      this.#room.holds(table, rowId, units, room);
    }
    this.#insertions = new Insertions(ctx.db);
  }

  /** {@link Hold} */
  async run(): Promise<CrossAnswer | { embeddedUnfiled: Unfile }> {
    if (!this.#inside) return await this.#run();
    const meter = new Meter(this.ctx);
    const metrics = await meter.metrics();
    const standing = Meter.usage(metrics);
    try {
      return await this.#run(metrics);
    } catch (error) {
      const own = Unfiled.decode(error);
      const judgment =
        own === undefined
          ? await this.#refused(error)
          : own.kind === "judged"
            ? own.judgment
            : undefined;
      const unfiled: Unfile | undefined =
        judgment === undefined ? own : { kind: "judged", judgment };
      if (unfiled === undefined) throw error;
      const answer = Unfiled.encode(unfiled);
      if (own === undefined || Meter.wrote(standing, await meter.used())) throw answer;
      return answer.data;
    }
  }

  async #run(metrics?: TransactionMetrics): Promise<CrossAnswer> {
    const { args } = this;
    const [first, ...rest] = args.records;
    // docs/spec/sync/push.yaml, Batch
    if (rest.length > 0) throw hostedError("EMBEDDED_INVARIANT", "a crossing of several records");
    // docs/spec/sync/peers.yaml, Moved
    if (
      (args.from !== undefined || args.succeeds !== undefined) &&
      (first?.pushed.counter !== 0 || args.carried === true)
    )
      throw unmoved();
    if (
      (args.partition === undefined
        ? args.acked < 0
        : args.partition !== (this.#identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)) ||
      !(await this.#admit())
    )
      return await this.#unbind();
    for (const { pushed } of args.records)
      if (this.#through === undefined || pushed.counter > this.#through)
        for (const { table, localId } of Inserts.decode(pushed.inserts))
          this.#inserted.set(table, localId, true);
    const { held } = args;
    const places = held === undefined || first === undefined ? [] : Paged.decode(args.places);
    if (held !== undefined && first !== undefined) {
      this.#heads = new Heads(
        this.ctx,
        held,
        places,
        args.records.flatMap(({ pushed: { held: entries = [], randomSeed } }) =>
          entries.map((entry) => ({ ...entry, seed: randomSeed })),
        ),
        this.#inserted,
        this.#room,
      );
    }
    if (this.#admitted.kind === "unread" && (first !== undefined || args.partition === undefined)) {
      let named;
      if (first === undefined) named = await Replicas.named(this.ctx.db, args.replicaId);
      else {
        [this.#viewed] = await Promise.all([
          Admissions.view(this.ctx, new Writer(new Uint8Array(this.#writer)).hex),
          metrics === undefined ? undefined : this.#heads?.begin(metrics),
        ]);
        named = this.#viewed.admission;
      }
      if (args.partition === undefined && !(await this.#binds(named))) return await this.#unbind();
      if (this.#viewed !== undefined) {
        await Stamp.admitted(this.ctx, args.epoch, this.#viewed.stood);
        this.#admitted = {
          kind: "viewed",
          admissions: new Admissions(this.ctx, undefined, this.#viewed),
        };
      }
    }
    for (const { table, rowId, row } of places)
      if (row.gone !== undefined)
        this.#dropped.set(table, rowId, { table, rowId, fields: row.gone });
    // docs/spec/fields/ids.yaml, Prefix; docs/spec/mutations/admission.yaml, Bound
    if (
      (args.retired ?? []).length > 0 &&
      (args.partition === undefined ||
        (await Replicas.binds(
          this.ctx.db,
          await Replicas.named(this.ctx.db, args.replicaId),
          args.replicaRoot,
          this.#caller,
        )))
    ) {
      const identity = this.#identity;
      await Replicas.seal(this.ctx, {
        ...(identity === undefined ? {} : { identity }),
        root: args.replicaRoot,
        retired: args.retired ?? [],
      });
    }
    if (first !== undefined) await this.#record(first);
    return await this.#finish();
  }

  /** {@link Admitted}, {@link Bound} */
  async #admit(): Promise<boolean> {
    const { args } = this;
    if ((args.asked ?? []).length === 0) return true;
    const admitting = this.#spent.now();
    const { bound, answers, admission } = await Replicas.admit(this.ctx, {
      replicaId: args.replicaId,
      caller: this.#caller,
      root: args.replicaRoot,
      epoch: args.epoch,
      records: args.asked ?? [],
    });
    this.#spent.add("admit", admitting);
    if (!bound) return false;
    this.#bind(admission);
    this.#admitted = { kind: "asked", admissions: new Admissions(this.ctx, admission) };
    for (const told of answers) {
      this.#answer({ ...told, rows: [] });
      if (Outcome.cuts(told.outcome, { kind: "asked" }))
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
    }
    return true;
  }

  /** {@link Session} */
  async #binds(row: Viewed["admission"]): Promise<boolean> {
    if (!(await Replicas.binds(this.ctx.db, row, this.args.replicaRoot, this.#caller)))
      return false;
    this.#bind(row);
    return true;
  }

  /** {@link Session} */
  #bind(row: { readonly identity?: string | undefined } | null): void {
    const caller = this.#caller;
    if (caller.kind === "unread")
      this.#caller = { kind: "read", identity: row?.identity, session: caller.session };
  }

  /** {@link Session} */
  get #identity(): string | undefined {
    if (this.#caller.kind === "unread")
      throw hostedError("EMBEDDED_INVARIANT", "a caller no admission row bound");
    return this.#caller.identity;
  }

  /** {@link Session} */
  #stamp(admissions: Admissions): void {
    const { partition, carried, caller } = this.args;
    if (partition === undefined || carried === true || caller.session === undefined) return;
    const row = admissions.admission;
    if (row !== null && row.identity === this.#identity && row.session !== caller.session)
      admissions.settle({ session: caller.session });
  }

  /** {@link Bound} */
  async #unbind(): Promise<CrossAnswer> {
    const { asked = [], records } = this.args;
    for (const _ of [...asked, ...records.slice(0, 1)]) this.#answer(Cross.#unbound());
    return { ...(await this.#finish()), unbound: true };
  }

  /** {@link Admitted} */
  get #admissions(): Admissions {
    if (this.#admitted.kind === "unread")
      throw hostedError("EMBEDDED_INVARIANT", "a record its call read no admission row for");
    return this.#admitted.admissions;
  }

  /** {@link Admitted} */
  get #through(): number | undefined {
    return this.#admitted.kind === "unread"
      ? undefined
      : this.#admitted.admissions.admission?.readyThrough;
  }

  /** {@link RunsLaw} */
  async #record({ pushed, unrun, resent, stood, run }: Entry): Promise<void> {
    const through = this.#through;
    if (this.#reclaimed !== undefined) {
      this.#answer({
        outcome: Outcome.told({ kind: "after" }),
        readyThrough: this.#reclaimed,
        rows: [],
      });
      return;
    }
    if (through !== undefined && pushed.counter <= through) {
      // docs/spec/sync/push.yaml, Refused
      if (run === undefined || run.kind === "prepare" || this.args.carried === true)
        await this.#resent(pushed, resent ?? [], stood ?? []);
      else this.#answer({ outcome: "filed", readyThrough: through, rows: [] });
      return;
    }
    if (unrun !== undefined) {
      await this.#refuse(pushed, unrun.error, unrun.gone);
      return;
    }
    let prepared: readonly Prepared[] = [];
    const heads = this.#heads;
    if (heads !== undefined && (pushed.held ?? []).length > 0) {
      const unshown = await this.#unshown(heads, pushed);
      if (unshown !== undefined)
        return await this.#judge(
          pushed,
          {
            kind: "refused",
            error: unshown,
            held: (pushed.held ?? []).map(() => ({ verdict: "refused", code: unshown.code })),
          },
          run?.kind === "ran",
        );
      const preparing = this.#spent.now();
      const preparation = await heads.prepare(pushed, this.#hosted, this.#admissions);
      this.#spent.add("prepare", preparing);
      if (preparation.kind === "refused") {
        const { error, held } = heads.reject(pushed);
        return await this.#judge(
          pushed,
          { kind: "refused", error, held: [...held] },
          run?.kind === "ran",
        );
      }
      prepared = preparation.held;
    }
    if (run?.kind === "thrown") {
      const { error, audiences, files, stale } = run.thrown;
      const judged = await this.#judged(pushed, prepared, [], files, audiences);
      return await this.#judge(
        pushed,
        judged ?? (stale === true ? { kind: "stale" } : { kind: "refused", error }),
      );
    }
    const ran = await this.#step(pushed, prepared, run);
    this.#learn(ran, pushed);
    if (heads !== undefined && ran.held !== undefined)
      heads.left(ran.held.left, (id) => this.#minted.get(id));
    const { verdicts, agreed } =
      heads === undefined || ran.held === undefined || (pushed.held ?? []).length === 0
        ? { verdicts: [], agreed: true }
        : await heads.judge(pushed, prepared, ran.held.held, ran.held.wrote, this.#hosted);
    if (heads !== undefined && ran.held?.hosted !== undefined)
      await heads.hosted(ran.held.hosted, pushed.counter, (id) => this.#minted.get(id));
    if (heads !== undefined && ran.held !== undefined && ran.push.rendering)
      for (const { field, table, rowId, name, left } of ran.held.held) {
        if (left.kind === "removed") this.#rendered.delete(table, rowId, name);
        if (left.kind === "removed" || this.#bornRows.has(table, rowId)) continue;
        const value = await heads.shown(field, this.#hosted);
        this.#rendered.set(table, rowId, name, { table, rowId, field: name, value });
      }
    await this.#log({ pushed, ran, verdicts, agreed });
  }

  /** {@link Respelled} */
  readonly #hosted = (id: string): string | undefined => this.#spelled.get(id);

  /** {@link Hold}, docs/spec/sync/push.yaml, Resent */
  async #step(pushed: Sent, prepared: readonly Prepared[], run: Entry["run"]): Promise<Ran> {
    await this.#moved(pushed);
    switch (run?.kind) {
      case "ran": {
        const ran = steppedCrossing.decode(run.ran);
        await this.#check(pushed, prepared, ran);
        return ran;
      }
      case "prepare": {
        const step = decodeValue(
          preparedCrossing.encode({
            argued: prepared.flatMap(({ argument, expected }, at) =>
              argument === undefined ? [] : [{ at, argument, value: expected ?? null }],
            ),
            expected: (pushed.held ?? []).flatMap(({ field }, index) => {
              const head = prepared[index];
              return head === undefined
                ? []
                : [
                    {
                      field,
                      digest: head.digest,
                      ...(head.unminted === undefined ? {} : { unminted: head.unminted }),
                      ...(head.spelled === undefined ? {} : { spelled: head.spelled }),
                    },
                  ];
            }),
            files: await this.#files(pushed),
          }),
        );
        if (step === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a prepared record's step is no value");
        throw Unfiled.encode({ kind: "prepared", step });
      }
      case "thrown":
      case undefined:
        throw hostedError("EMBEDDED_INVARIANT", `a push crossed for ${pushed.functionName} unrun`);
    }
  }

  /** docs/spec/fields/log.yaml, Prepared; docs/spec/files/storage.yaml, Replayed */
  async #stale(
    pushed: Sent,
    prepared: readonly Prepared[],
    argued: Ran["argued"],
    claims: Ran["files"],
  ): Promise<boolean> {
    const files = await this.#files(pushed, claims);
    return (
      argued.some(({ at, digest: sent }) => {
        const head = prepared[at];
        return head?.argument !== undefined && sent !== digest(head.expected ?? null);
      }) ||
      claims.some(
        ({ sha256, size }, at) => files[at]?.sha256 !== sha256 || files[at]?.size !== size,
      )
    );
  }

  /** {@link Hold}, {@link Rooted}, docs/spec/fields/log.yaml, Prepared; docs/spec/files/storage.yaml, Replayed */
  async #check(pushed: Sent, prepared: readonly Prepared[], ran: Ran): Promise<void> {
    const judged = await this.#judged(pushed, prepared, ran.argued, ran.files, ran.audiences);
    if (judged !== undefined) await this.#judge(pushed, judged, true);
  }

  /** {@link Hold}, {@link Rooted}; docs/spec/fields/log.yaml, Prepared */
  async #judged(
    pushed: Sent,
    prepared: readonly Prepared[],
    argued: Ran["argued"],
    files: Ran["files"],
    audiences: readonly Deferral["root"][],
  ): Promise<Extract<Found, { kind: "stale" | "refused" }> | undefined> {
    const error = await this.#audited(audiences);
    if (error !== undefined) return { kind: "refused", error };
    const stale = await this.#stale(pushed, prepared, argued, files);
    if (stale && pushed.prepared !== true) return { kind: "stale" };
    if (stale)
      return {
        kind: "refused",
        error: await Runs.refusal(
          this.ctx,
          hostedError("EMBEDDED_INVARIANT", "a record prepared first went stale"),
          undefined,
        ),
      };
    return undefined;
  }

  /** {@link Entrusted} */
  async #unshown(heads: Heads, pushed: Sent): Promise<Refused | undefined> {
    const argued = heads.argued(pushed);
    if (argued.length === 0) return undefined;
    const capabilities = await this.#admissions.capabilities();
    const unshown = argued.find(
      ({ table, rowId, name, cap, upTo }) =>
        capabilities.refusal(this.#identity, { table, rowId, name }, upTo, cap) !== undefined,
    );
    return unshown === undefined
      ? undefined
      : {
          code: "EMBEDDED_REJECTED",
          reason: `${unshown.table}.${unshown.name} of ${unshown.rowId} was named as an argument its caller was never shown.`,
        };
  }

  /** {@link Hold} */
  async #judge(pushed: Sent, found: Found, returned = false): Promise<void> {
    if (returned) throw this.#unfiled(found);
    if (found.kind !== "refused") {
      this.#answer({ ...this.#told(found), rows: [] });
      return;
    }
    const told = (await this.#admissions.next(await this.#claimed(pushed))).answer();
    // docs/spec/sync/push.yaml, Refused
    if (told === undefined) throw this.#unfiled(found);
    this.#answer({ ...told, rows: [] });
  }

  /** docs/spec/sync/push.yaml, Refused */
  #told(found: Exclude<Found, { kind: "refused" }>) {
    return {
      outcome: found.kind,
      readyThrough: this.#through ?? -1,
      ...(found.kind === "reseal" ? { reseal: found.reseal } : {}),
    };
  }

  /** docs/spec/sync/push.yaml, Refused */
  #unfiled(found: Found): ReturnType<typeof Unfiled.encode> {
    return Unfiled.encode({
      kind: "judged",
      judgment: found.kind === "refused" ? found : { kind: "told", told: this.#told(found) },
    });
  }

  /** {@link Hold} */
  get #inside(): boolean {
    return this.args.records.some(({ run }) => run?.kind === "ran" || run?.kind === "prepare");
  }

  /** {@link Rooted} */
  async #audited(audiences: readonly Deferral["root"][]): Promise<Refused | undefined> {
    const keyrings = new Keyrings(this.ctx);
    const read = new Rows<Rootedness>();
    for (const { table, row, refuse, message } of audiences) {
      const rooted = read.get(table, row) ?? (await keyrings.rooted(table, row));
      read.set(table, row, rooted);
      if (refuse.includes(rooted))
        return await Runs.refusal(
          this.ctx,
          hostedError("EMBEDDED_INVALID_ARGUMENT", message),
          undefined,
        );
    }
    return undefined;
  }

  /** {@link Audience}; docs/spec/sync/keys.yaml, Withheld, Resealed */
  async #sealed(
    {
      senders = [],
      principal,
      resealed = [],
    }: { senders?: readonly AudienceHandle[]; principal?: string; resealed?: readonly string[] },
    rooted: Rows<true> | undefined,
  ): Promise<Extract<Found, { kind: "refused" | "reseal" }> | undefined> {
    const decided = await this.#senders.decide({ handles: senders, principal, resealed, rooted });
    switch (decided?.kind) {
      case undefined:
        return undefined;
      case "refused":
        return { kind: "refused", error: await Runs.refusal(this.ctx, decided.error, undefined) };
      case "reseal":
        return { kind: "reseal", reseal: decided.reseal };
    }
  }

  /** {@link Files} */
  async #files(
    pushed: Sent,
    stored: readonly { storageId: string }[] = pushed.files,
  ): Promise<(Carried | null)[]> {
    if (stored.length === 0) return [];
    await new Stamp(this.ctx.db).ensure();
    return await Uploads.carried(
      this.ctx.db,
      {
        ...(this.#identity === undefined ? {} : { identity: this.#identity }),
        replicaId: ReplicaName.held(this.args.replicaId).id,
      },
      stored.map(({ storageId }) => storageId),
    );
  }

  #learn(ran: Ran, pushed: Sent): void {
    for (const { table, id, localId } of new Inserts(pushed.inserts).taken(
      ran.push.effects?.inserts ?? "",
    )) {
      this.#minted.set(id, localId);
      if (this.#inserted.has(table, localId)) this.#inserted.set(table, id, true);
    }
    for (const row of ran.dropped) this.#dropped.set(row.table, row.rowId, row);
    for (const row of ran.born) this.#bornRows.set(row.table, row.rowId, row);
    for (const { id, lineage } of ran.held?.spelled ?? []) this.#spelled.set(lineage, id);
  }

  /** {@link SettledLaw}, {@link Hold} */
  async #log(pending: Unflushed): Promise<void> {
    const { ctx } = this;
    const logging = this.#spent.now();
    const admissions = this.#admissions;
    const identity = this.#identity;
    const record = {
      ...pending.ran.push,
      ...(identity === undefined ? {} : { identity }),
      envelope: enveloped(this.args.replicaId, pending.pushed),
    };
    // docs/spec/sync/keys.yaml, Borne
    const decided =
      record.roots === undefined
        ? undefined
        : await new Carrier(record.roots, record.stood ?? []).decide(
            new Keyrings(ctx),
            record.effects?.inserts ?? "",
            (table) => (record.sealing ?? []).includes(table),
          );
    if (decided?.kind === "denied") throw hostedError("EMBEDDED_INVALID_ARGUMENT", DENIED);
    // docs/spec/fields/sealed.yaml, Audience; docs/spec/mutations/admission.yaml, Superseded
    if (!(await this.#senders.hold(record.room?.units ?? [])))
      throw this.#unfiled({
        kind: "refused",
        error: await Runs.refusal(ctx, movedRefused(MOVED), undefined),
      });
    const sealed = await this.#sealed(record, decided?.rows);
    if (sealed !== undefined) throw this.#unfiled(sealed);
    const replicas = await admissions.next({ ...record, ...this.#gap });
    const framed = await framing(
      this.#room,
      record,
      admissions.signer,
      (await admissions.marks(new Writer(new Uint8Array(record.writer)).hex))?.claimed,
    );
    const answered = await logged(
      ctx,
      record,
      { replicas, admissions, insertions: this.#insertions },
      this.#spent,
    );
    const { signer } = this.#room;
    if (signer !== undefined) admissions.settle({ signer });
    await roomed(this.#room, record, framed);
    // docs/spec/sync/keys.yaml, Borne
    if (decided !== undefined) await Cross.#root(ctx, decided);
    for (const { principal, table, row } of record.admits ?? [])
      await new Keyrings(ctx).admit(ctx, principal, table, row);
    await this.#settled(pending, answered);
    this.#flushed.push(pending.ran);
    this.#spent.add("log", logging);
  }

  /** {@link SettledLaw}, {@link Hold} */
  async #flush(): Promise<Partial<Awaited<ReturnType<Heads["log"]>>> | undefined> {
    if (this.#admitted.kind === "unread") return undefined;
    const logging = this.#spent.now();
    const admissions = this.#admissions;
    const owed = this.#flushed.length === 0 ? {} : this.#owed();
    const folded =
      this.#heads === undefined
        ? { owed }
        : await this.#heads.log(admissions, this.#identity, owed);
    this.#stamp(admissions);
    await admissions.file();
    await admissions.close();
    await new Meter(this.ctx).hold(folded.owed);
    this.#spent.add("log", logging);
    if ("landed" in folded)
      for (const landed of Paged.decode(folded.landed)) this.#landed.push(landed);
    return folded;
  }

  /** {@link Hold} */
  async #refused(error: unknown): Promise<Judgment | undefined> {
    const data = recordOf(((await new Meter(this.ctx).refuse(error)) ?? Object(error)).data);
    if (
      data?.code !== "EMBEDDED_INADMISSIBLE" ||
      (data.refusal !== undefined && data.refusal !== "limitExceeded")
    )
      return undefined;
    const reason = typeof data.message === "string" ? data.message : "its fold refused it";
    return { kind: "refused", error: Runs.limited(reason) };
  }

  /** {@link Ranged} */
  #owed(): Partial<Usage> {
    const rows = this.#owing();
    this.#heads?.owe(rows);
    let owed: Partial<Usage> = {};
    for (const [table, rowId, { bytes = 0, added }] of rows.entries()) {
      const read = this.#snapped.get(table, rowId)?.row;
      owed = Meter.plus(owed, {
        ...(read === undefined || read === null
          ? {}
          : { bytesRead: DocumentSize.value(read), documentsRead: 1 }),
        bytesWritten: bytes + added,
        documentsWritten: 1,
      });
    }
    return owed;
  }

  /** {@link Ranged} */
  #owing(): Rows<Owes> {
    const gone = new Rows<true>();
    const rows = new Rows<Owes>();
    for (const { held, owing } of this.#flushed) {
      for (const { table, rowId } of held?.gone ?? []) gone.set(table, rowId, true);
      for (const { table, rowId, ...owed } of Paged.decode(owing ?? []))
        rows.set(table, rowId, { ...owed, added: 0, values: new Map() });
    }
    for (const [table, rowId] of gone.entries()) rows.delete(table, rowId);
    const at = (table: string, rowId: string): Owes => {
      const born = this.#bornRows.get(table, rowId);
      const row = this.#snapped.get(table, rowId)?.row;
      const owes: Owes = rows.get(table, rowId) ?? {
        ...(this.#heads?.holds(table, rowId) === true
          ? {}
          : { bytes: born?.bytes ?? DocumentSize.value(row ?? {}) }),
        added: 0,
        values: new Map(),
      };
      rows.set(table, rowId, owes);
      return owes;
    };
    for (const [, , , { table, rowId, field, value }] of this.#rendered.entries()) {
      if (gone.has(table, rowId)) continue;
      const owes = at(table, rowId);
      if (value === undefined) continue;
      if (this.#heads?.holds(table, rowId, field) === true) owes.values.set(field, value);
      else owes.added += Patched.bytes(field, value);
    }
    const units = new Rows<Written[]>();
    for (const unit of this.#room.written)
      if (!gone.has(unit.table, unit.rowId)) units.group(unit.table, unit.rowId, unit);
    for (const [table, rowId, written] of units.entries())
      at(table, rowId).added += this.#room.adds(table, rowId, written);
    return rows;
  }

  async #settled(
    { pushed, ran, verdicts }: Unflushed,
    { admission: _admission, ...answered }: Awaited<ReturnType<typeof logged>>,
  ): Promise<void> {
    this.#applied = true;
    this.#answer({
      ...answered,
      rows: ran.rows,
      ...(ran.same === undefined ? {} : { same: ran.same }),
      ...(verdicts.length === 0 ? {} : { held: Judged.encode(verdicts) }),
      counter: pushed.counter,
    });
  }

  #answer(held: Answer): void {
    this.#answers.push(held);
    for (const { field, digest, own } of Paged.decode(held.bare ?? [])) {
      if (this.#bare.has(field)) continue;
      this.#bare.set(field, {
        field,
        chunks: { kind: "unstarted", row: { digest }, ...(own === undefined ? {} : { own }) },
      });
    }
  }

  /** {@link Moved} */
  async #moved(pushed: Sent): Promise<Move | undefined> {
    const { from, succeeds } = this.args;
    if (from === undefined && succeeds === undefined) return undefined;
    if (
      pushed.counter !== 0 ||
      this.args.carried === true ||
      from === undefined ||
      succeeds === undefined ||
      !Number.isSafeInteger(from) ||
      from < 0
    )
      throw unmoved();
    const [row, next] = await Promise.all([
      Replicas.row(this.ctx.db, succeeds),
      Ancestry.next(this.ctx.db, succeeds),
    ]);
    const writer = new Writer(new Uint8Array(this.#writer)).hex;
    if (
      row?.readyThrough === undefined ||
      row.root !== this.args.replicaRoot ||
      row.identity !== this.#identity ||
      (next !== undefined && next.writer.hex !== writer)
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A push's move names no admitted writer of its root, or one another writer took over.",
      );
    return { from, succeeds };
  }

  async #claimed(pushed: Sent) {
    const { args } = this;
    const moved = await this.#moved(pushed);
    const identity = this.#identity;
    return {
      writer: this.#writer,
      ...(identity === undefined ? {} : { identity }),
      root: args.replicaRoot,
      envelope: enveloped(args.replicaId, pushed),
      clock: pushed.clock,
      minted: pushed.minted,
      ...(moved === undefined ? {} : { moved }),
      ...keptRows(pushed),
      acked: args.acked,
      epoch: args.epoch,
      ...this.#gap,
    };
  }

  /** {@link Gap} */
  get #gap(): { gap?: true } {
    const { replayed, asked = [] } = this.args;
    return replayed === true && asked.length === 0 ? { gap: true } : {};
  }

  /** {@link Resend}, {@link Born} */
  async #resent(
    pushed: Sent,
    roots: NonNullable<Entry["resent"]>,
    stood: NonNullable<Entry["stood"]>,
  ): Promise<void> {
    const replicas = await this.#admissions.next(await this.#claimed(pushed));
    const told = replicas.answer("asked");
    if (told === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a resent record its admission row admits to run");
    this.#answer({ ...told, rows: [] });
    const receipt = replicas.exact;
    await Cross.#root(
      this.ctx,
      await new Carrier(roots, stood).decide(
        new Keyrings(this.ctx),
        receipt === undefined || receipt.error !== undefined
          ? undefined
          : (receipt.effects?.inserts ?? ""),
      ),
    );
  }

  /** docs/spec/sync/keys.yaml, Borne */
  static async #root(this: void, ctx: MutationCtx, decided: Decision): Promise<void> {
    if (decided.kind === "denied") return;
    const keyrings = new Keyrings(ctx);
    for (const call of decided.calls) await keyrings.append(ctx, call, decided);
  }

  /** {@link Admitted}, {@link Collected} */
  async #refuse(
    pushed: Sent,
    error: Refused,
    gone: readonly Dropped[],
    held?: readonly HeldAnswer[],
  ): Promise<void> {
    const { ctx } = this;
    for (const row of gone) this.#dropped.set(row.table, row.rowId, row);
    const replicas = await this.#admissions.next(await this.#claimed(pushed));
    const told = replicas.answer();
    if (told !== undefined) {
      this.#answer({ ...told, rows: [] });
      return;
    }
    const settled = await replicas.settle(
      Outcome.ran(Outcome.thrown(error)),
      undefined,
      error,
      [],
      held === undefined ? undefined : Judged.encode(held),
    );
    const rooms = new Rooms(ctx);
    const writer = new Writer(new Uint8Array(this.#writer)).hex;
    await rooms.release(writer, pushed.counter);
    await rooms.pass(writer, pushed.claims ?? pushed.failed?.claims ?? []);
    this.#answer({ ...settled, rows: [] });
  }

  /** {@link Hold}, {@link Born} */
  async #finish(): Promise<CrossAnswer> {
    const folded = await this.#flush();
    await new Collect(this.ctx).start(
      new Pass(this.ctx),
      [...this.#dropped.entries()].map(([, , row]) => row),
    );
    const landed = [...this.#bare.values(), ...this.#landed];
    const caps =
      this.args.caps === true && this.#answers.some((answer) => answer.births !== undefined)
        ? (this.#admitted.kind === "unread"
            ? await Secret.open(this.ctx.db)
            : await this.#admitted.admissions.secret()
          ).caps.slice().buffer
        : undefined;
    await Folder.retire(
      new ConvexStore(this.ctx),
      this.#flushed.flatMap(({ outweighed }) => outweighed ?? []),
      folded?.owed ?? {},
    );
    return {
      answers: this.#answers,
      ...(landed.length === 0 ? {} : { chunks: Paged.encode(landed) }),
      ...(caps === undefined ? {} : { caps }),
      ...(this.#caller.kind === "unread" || this.#caller.identity === undefined
        ? {}
        : { identity: this.#caller.identity }),
      contexts: this.#flushed.reduce(
        (sum, { contexts }) => sum + contexts,
        this.#flushed.length > 0 ? 1 : 0,
      ),
      segments: Object.entries(this.#spent.wire.spent).map(([name, ms]) => ({ name, ms })),
      final: {
        applied: this.#applied,
        rendered: [...this.#rendered.entries()].map(([, , , render]) => render),
        entered: folded?.entered ?? [],
        units: this.#room.written,
      },
    };
  }

  static #unbound(this: void): Answer {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1, rows: [] };
  }
}
