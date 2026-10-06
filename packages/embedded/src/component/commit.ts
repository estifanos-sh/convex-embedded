import { ConvexError, type Infer, type Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../lib/error";
import { record } from "../lib/record";
import { Editor } from "../merge/editor";
import { Nested } from "../merge/nested";
import { Structure } from "../merge/structure";
import { Arena } from "./merge/arena";
import { bytesHash } from "../lib/hash";
import { Ledger } from "./ledger";
import { Effects } from "./merge/effect";
import { SEED_ACTOR, hex, hostedActor, unhex } from "../merge/identity";
import { inadmissible } from "../merge/inadmissible";
import { ADMISSION_CODES, Refusal } from "../merge/refusal";
import { Admission, type Placed } from "./merge/admission";
import { Rows } from "./merge/rows";
import { Slots } from "./merge/slots";
import { Materialize } from "./materialize";
import { fits } from "../merge/limits";
import { Writer } from "./merge/writer";
import { FieldEngine, Update, groupId, rootKind } from "./merge/engine";
import { Frame } from "../merge/frame";
import { Fields } from "./merge/field";
import type {
  commitRequestValidator,
  editRequestValidator,
  editedValidator,
  mergeEffectValidator,
  settlementValidator,
  writeRequestValidator,
  writtenValidator,
} from "./model";
import type { Doc, Id, MutationCtx } from "./server";
import { MAX_MATERIALIZE_FIELDS, MAX_ROWS, MAX_SOURCE_EFFECTS } from "./bounds";

type Field = Doc<"fields">;
type Request = Infer<typeof commitRequestValidator>;
type Settlement = Infer<typeof settlementValidator>;
type MergeEffect = Infer<typeof mergeEffectValidator>;
type EditRequest = Infer<typeof editRequestValidator>;
type Edited = Infer<typeof editedValidator>;
type WriteRequest = Infer<typeof writeRequestValidator>;
type Written = Infer<typeof writtenValidator>;

type Target = { table: string; rowId: string };
type Witnesses = Extract<Request, { kind: "apply" }>["witnesses"];

const MAX_MERGE_PAYLOAD_BYTES = 1_048_576;
const MAX_MERGE_WITNESSES = 8192;

/** The frames an effect's payload carries, or none when it does not decode. */
const groupFrames = (payload: ArrayBuffer): readonly Frame[] => {
  try {
    return Update.decode(new Uint8Array(payload)).frames;
  } catch {
    return [];
  }
};

/** The groups an effect's payload carries, or none when it does not decode. */
const groupIds = (payload: ArrayBuffer): readonly string[] =>
  groupFrames(payload).map((frame) => frame.group.id);

/**
 * One replicated mutation's push: its settlement recorded against the replica's ledger, its
 * merge effects appended to their fields' logs, and its retained revisions written — or the settlement it already has when the push is a replay.
 */
export class Commit {
  readonly #fields: Fields<MutationCtx>;
  readonly #effects: Effects<MutationCtx>;
  /** What this commit placed on each field, applied to its arena once the commit placed it all. */
  readonly #pending = new Map<
    Id<"fields">,
    { field: Field; bytes: number; frames: Frame[]; placed: Placed[] }
  >();
  readonly #ledger: Ledger<MutationCtx>;
  /** The arena pages this call read and wrote, so it reads each one once. */
  readonly #arena: Arena<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#arena = new Arena(ctx);
    this.#fields = new Fields(ctx, this.#arena);
    this.#effects = new Effects(ctx);
    this.#ledger = new Ledger(ctx);
  }

  async apply(request: Request): Promise<Settlement> {
    this.#bounds(request);
    // The fields the effects address are independent of the replay checks, so their rows are
    // read in the same round as the ledger rather than one round later, effect by effect.
    const fields = new Map<string, Promise<Field | null>>();
    if (request.kind === "apply") {
      for (const effect of request.merge) {
        const key = JSON.stringify([effect.table, effect.rowId, effect.field]);
        if (!fields.has(key)) fields.set(key, this.#fields.read(effect));
      }
    }
    const [, replayPrior, logicalPrior, token] = await Promise.all([
      this.#ledger.progress(
        request.identity,
        request.replicaId,
        request.commitSeq,
        request.consumedSeq,
      ),
      this.#ledger.replay(request.identity, request.replayId),
      // A first attempt carries its mutation id as its replay id, and a retry only ever follows
      // a settled attempt, so the replay probe already finds any row this mutation has.
      request.replayId === request.settlement.mutationId
        ? null
        : this.#ledger.logical(request.identity, request.settlement.mutationId),
      this.#ledger.token(request.tokenHash),
      ...fields.values(),
    ]);
    if (token && token.fingerprint !== request.fingerprint) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_TOKEN_REUSE",
        message: "Replay token was reused for a different mutation.",
      });
    }
    if (replayPrior) {
      const outcome = replayPrior.settlement.outcome;
      const same =
        replayPrior.logicalFingerprint === request.logicalFingerprint &&
        (replayPrior.fingerprint === request.fingerprint || outcome === "applied");
      if (!same) this.#reused(outcome);
      this.#duplicate(replayPrior.settlement);
    }
    if (logicalPrior) {
      if (logicalPrior.logicalFingerprint !== request.logicalFingerprint)
        this.#reused(logicalPrior.settlement.outcome);
      if (logicalPrior.settlement.outcome === "applied") this.#duplicate(logicalPrior.settlement);
    }

    if (request.kind === "apply") {
      const lineages = new Map(
        (request.lineages ?? []).map(({ ordinal, lineage }) => [ordinal, lineage]),
      );
      for (const insert of request.settlement.inserts) {
        await this.#fields.insert(
          insert,
          request.settlement.mutationId,
          lineages.get(insert.ordinal),
        );
      }
      const targets = request.changes.map(({ table, rowId }) => ({ table, rowId }));
      await this.#witness(request.replicaId, request.witnesses, targets);
      await this.#fields.detach(request.changes.filter((change) => change.op === "del"));
      const ordinals = new Map<string, number>();
      const carried = request.merge.map(({ payload }) => groupIds(payload));
      for (const [index, effect] of request.merge.entries()) {
        if (hostedActor(effect.actorId) !== undefined) {
          throw inadmissible("actorMismatch");
        }
        const key = JSON.stringify([effect.table, effect.rowId, effect.field]);
        const ordinal = ordinals.get(key) ?? 0;
        ordinals.set(key, ordinal + 1);
        const following = new Set(
          request.merge.flatMap((other, at) =>
            at > index && JSON.stringify([other.table, other.rowId, other.field]) === key
              ? (carried[at] ?? [])
              : [],
          ),
        );
        const written = await this.#write(
          effect,
          ordinal,
          request.settlement,
          targets,
          (await fields.get(key)) ?? null,
          following,
          request.replicaId,
        );
        fields.set(key, Promise.resolve(written));
      }
      await this.#apply();
    }
    const settlement: Settlement = {
      ...request.settlement,
      merge:
        request.kind === "apply"
          ? request.merge.map(({ effectId, table, rowId, field, kind, hash }) => ({
              effectId,
              table,
              rowId,
              field,
              kind,
              hash,
            }))
          : [],
      authoritative: request.changes,
    };
    if (settlement.outcome === "rebase") return settlement;
    await this.#ledger.write(request, settlement, token);
    return settlement;
  }

  /**
   * Author the edits a mutation no device ran made to one field, as the field's hosted
   * writer, standing on everything the field holds, and place the group through the same admission
   * as a device's, all in the mutation's transaction. The group is the one `writer` named.
   */
  async edit(request: EditRequest): Promise<Edited> {
    const { next, frame } = await new Writer(this.ctx, this.#arena).author(
      request,
      request.plan,
      new Uint8Array(request.group),
    );
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    await this.#write(
      {
        effectId: `hosted:${frame.group.id}`,
        actorId: hex(next.actor),
        table: request.table,
        rowId: request.rowId,
        field: request.field,
        kind: request.kind,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
      0,
      undefined,
      [],
      next.found,
      new Set(),
      undefined,
    );
    await this.#apply();
    return { update: payload };
  }

  /**
   * A hosted write of a document or a rich text, in one call: the value written is diffed against
   * the field as it stands, compiled and authored as the hosted writer's next group, applied, and
   * the field read back as it now renders, for the copy its row keeps. The cut, the apply and the
   * read share one arena, so the call reads the field's pages once and the pages it wrote.
   */
  async write(request: WriteRequest): Promise<Written> {
    const { value, shape, document, ...at } = request;
    const writer = new Writer(this.ctx, this.#arena);
    const cut = await writer.cut(at, undefined, [], shape);
    const next = await writer.next(at);
    const group = groupId(next.actor, next.counter);
    const scope = { lineage: next.lineage };
    const editor = new Editor(at.kind, {
      open: () => Promise.resolve({ group, scope }),
      read: () =>
        Promise.reject(
          hostedError("EMBEDDED_INVARIANT", "A write's cut answers its diff's reads."),
        ),
    });
    const nested = new Nested(editor, Structure.decode(cut.structure, scope));
    try {
      await (document === undefined
        ? nested.text(cut.value, value)
        : nested.write(document, cut.value, value));
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
    if (editor.empty) return {};
    const { update } = await this.edit({ ...at, plan: editor.plan(), group: group.slice().buffer });
    const [read] = await new Materialize(this.ctx, this.#arena).read([
      {
        ...at,
        fields: [at.field],
        ...(shape === undefined ? {} : { shapes: { [at.field]: shape } }),
      },
    ]);
    return { update, value: record(read?.values)?.[at.field] };
  }

  /**
   * Apply what this commit placed on each field to its arena, once per field: a commit carrying
   * many groups of one field applies them together.
   */
  async #apply(): Promise<void> {
    for (const { field, bytes, frames, placed } of this.#pending.values())
      await this.#fields.apply(field, bytes, frames, placed);
    this.#pending.clear();
  }

  #bounds(request: Request): void {
    if (request.changes.length > MAX_ROWS) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded commit accepts at most ${MAX_ROWS} row changes.`,
      );
    }
    if (request.kind !== "apply") return;
    if (request.merge.length > MAX_SOURCE_EFFECTS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded commit carries too many merge effects.",
      );
    const targets = new Set<string>();
    let previous = -1;
    for (const insert of request.settlement.inserts) {
      // The device inserts the run made a row for: a subset of its ordinals, ascending.
      if (!Number.isInteger(insert.ordinal) || insert.ordinal <= previous) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge settlement insert ordinals must ascend.",
        );
      }
      previous = insert.ordinal;
      const target = JSON.stringify([insert.table, insert.id]);
      if (targets.has(target))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge settlement inserts must identify unique rows.",
        );
      targets.add(target);
    }
    let bytes = 0;
    const ids = new Set<string>();
    const fields = new Set<string>();
    const actors = new Set<string>();
    for (const effect of request.merge) {
      if (ids.has(effect.effectId))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "Embedded commit carries a duplicate merge effect ID.",
        );
      ids.add(effect.effectId);
      fields.add(JSON.stringify([effect.table, effect.rowId, effect.field]));
      actors.add(effect.actorId);
      bytes += effect.payload.byteLength;
    }
    if (
      bytes > MAX_MERGE_PAYLOAD_BYTES ||
      fields.size > MAX_MATERIALIZE_FIELDS ||
      actors.size > MAX_MATERIALIZE_FIELDS
    ) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded commit exceeds its merge payload, field, or actor bounds.",
      );
    }
  }

  #reused(priorOutcome: Settlement["outcome"]): never {
    throw new ConvexError({
      code: "EMBEDDED_MUTATION_ID_REUSE",
      message: "Mutation ID was reused for a different logical mutation or replay attempt.",
      priorOutcome,
    });
  }

  /**
   * A replay of an applied mutation answers with the settlement it already has; the replicated
   * mutation re-addresses its effects to the rows the replay names.
   */
  #duplicate(settlement: Settlement): never {
    throw new ConvexError({
      code: "EMBEDDED_DUPLICATE",
      message: "Mutation was already applied.",
      settlement,
    });
  }

  /**
   * Refuse a commit whose witnesses no longer hold: a field advanced past what the replica read
   * by an actor another replica (or the deployment) authors as, or appeared where the replica saw
   * none. The replica's own groups past its read were in the field its handler read.
   */
  async #witness(
    replicaId: string,
    witnesses: Witnesses,
    targets: readonly Target[],
  ): Promise<void> {
    if (witnesses.length > MAX_MERGE_WITNESSES) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded commit accepts at most ${MAX_MERGE_WITNESSES} merge witnesses; this mutation read ${witnesses.length} collaborative fields, so read fewer per mutation or split it.`,
      );
    }
    const seen = new Set<string>();
    let stale = false;
    for (const witness of witnesses) {
      const key = JSON.stringify([witness.table, witness.rowId, witness.field]);
      if (seen.has(key))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "Embedded commit carries a duplicate merge witness.",
        );
      seen.add(key);
      const current = await this.#fields.read(witness);
      const active = current && !current.detached ? current : null;
      const holds = active ? await this.#holds(active, witness.cursor, replicaId) : witness.genesis;
      stale ||= !holds;
    }
    if (stale) {
      throw new ConvexError({
        code: "EMBEDDED_REBASE",
        message: "An authoritative merge dependency advanced after the local mutation ran.",
        targets: targets.map(({ table, rowId }) => ({ table, rowId })),
      });
    }
  }

  async #holds(field: Field, cursor: string | undefined, replicaId: string): Promise<boolean> {
    const floor = cursor === undefined ? undefined : Effects.decode(cursor);
    if (cursor !== undefined && floor === undefined) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge cursor is not a commit timestamp.");
    }
    return await this.#effects.unmoved(field, floor, replicaId);
  }

  async #write(
    effect: MergeEffect,
    ordinal: number,
    settlement: Request["settlement"] | undefined,
    targets: readonly Target[],
    found: Field | null,
    following: ReadonlySet<string>,
    replicaId: string | undefined,
  ): Promise<Field> {
    // Empty bytes are an update with no frame: `truncated`, as every other ingest path answers.
    if (effect.payload.byteLength === 0) throw inadmissible("truncated");
    if (effect.effectId.length === 0 || effect.payload.byteLength > MAX_MERGE_PAYLOAD_BYTES) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `merge payload must contain 1-${MAX_MERGE_PAYLOAD_BYTES} bytes.`,
      );
    }
    if (effect.hash !== (await bytesHash(effect.payload))) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge effect hash does not match its causal bytes.",
      );
    }
    if (
      !/^[0-9a-f]{32}$/.test(effect.actorId) ||
      effect.actorId === "00000000000000000000000000000000"
    ) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge actor ID must be a nonzero lowercase 32-hex string.",
      );
    }
    const { intent } = effect;
    if (intent.op === "initialize" && effect.actorId !== SEED_ACTOR) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge initialization must use the reserved seed actor.",
      );
    }
    // `kind` comes from the schema-bound push artifact whose runtime digest this protocol
    // verified; the first effect fixes it on the field row and later effects may not change it.
    if (found && found.kind !== effect.kind) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind or storage does not match the active field.",
      );
    }
    // A deleted row's field is detached: its root is no longer live, so an append is refused in
    // the one refusal vocabulary rather than failing untyped, and its history stays as it was.
    if (found?.detached) throw inadmissible("targetNotLive");
    const field = found ?? (await this.#fields.create(effect, effect.kind, { slots: true }));
    // The lineage, the prior effect, and the placement are independent reads of one field. A
    // replayed effect is settled from `prior` alone: its placement against a clock that already
    // holds it is not consulted, so that outcome is held, not thrown.
    const [, prior, placement] = await Promise.all([
      this.#fields.lineage(effect, settlement),
      this.#effects.read(field, effect.effectId),
      this.#place(field, effect, targets, following).then(
        (groups) => ({ groups }),
        (error: unknown) => ({ error }),
      ),
    ]);
    if (effect.actorId !== SEED_ACTOR && (await this.#effects.foreign(field, effect.actorId))) {
      throw inadmissible("foreignField");
    }
    if (prior) {
      if (!Effects.same(prior, effect)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge effect ID was reused with different causal bytes.",
        );
      }
      return field;
    }
    if (!("groups" in placement)) throw placement.error;
    const slots = await Slots.plan(this.ctx, field, effect.payload, placement.groups);
    const placed = new Set(placement.groups.map(({ groupId }) => groupId));
    const pending = this.#pending.get(field._id) ?? {
      field,
      bytes: 0,
      frames: [],
      placed: [],
    };
    pending.bytes += effect.payload.byteLength;
    pending.frames.push(...groupFrames(effect.payload).filter(({ group }) => placed.has(group.id)));
    pending.placed.push(...placement.groups);
    // Rows bound the projection from above; only a field they cannot clear is measured exactly,
    // with every group this commit places on it before this one.
    if (slots instanceof Slots && !slots.within) {
      const value = await new Materialize(this.ctx, this.#arena).placed(
        field,
        pending.frames,
        pending.placed,
      );
      if (!fits(value)) throw inadmissible("limitExceeded");
    }
    this.#pending.set(field._id, pending);
    await this.#effects.write(field, effect, ordinal, placement.groups, replicaId);
    if (slots === "unrecorded")
      await this.ctx.db.patch("fields", field._id, { slotted: undefined });
    else await slots?.write(this.ctx);
    return field;
  }

  /**
   * Place an effect's groups on the field's clock. An initializer is re-derived from the value its
   * row was inserted with. An authored update is judged by the field's admission against the rows
   * it names.
   */
  async #place(
    field: Field,
    effect: MergeEffect,
    targets: readonly Target[],
    following: ReadonlySet<string>,
  ): Promise<readonly Placed[]> {
    if (effect.intent.op !== "merge") {
      // An initializer stands only on an empty field, which one row answers.
      if (await this.#fields.occupied(field)) throw inadmissible("intentMismatch");
      const engine = new FieldEngine(unhex(await this.#fields.canonical(field)));
      const verdict = await engine.verify(
        { kind: effect.kind, actorId: effect.actorId, intent: effect.intent },
        effect.payload,
      );
      if (verdict === "refused") throw inadmissible("intentMismatch");
      if (verdict === "deferred") throw this.#deferred(targets);
      const placed = engine.placed();
      if (placed === undefined) {
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "merge initializer was admitted without a placement.",
        );
      }
      return [placed];
    }
    if (effect.intent.updateHash !== effect.hash) throw inadmissible("intentMismatch");
    if (effect.actorId === SEED_ACTOR) throw inadmissible("actorMismatch");
    let frames;
    try {
      frames = Update.decode(new Uint8Array(effect.payload)).frames;
    } catch (error) {
      const code = ADMISSION_CODES.find(
        (known) => error instanceof Refusal && known === error.code,
      );
      if (code === undefined) throw error;
      throw inadmissible(code);
    }
    if (frames.length === 0) throw inadmissible("emptyGroup");
    if (frames.some((frame) => frame.group.actorId !== effect.actorId)) {
      throw inadmissible("actorMismatch");
    }
    return await this.#admit(field, effect.kind, frames, targets, following);
  }

  async #admit(
    field: Field,
    kind: MergeEffect["kind"],
    frames: readonly Frame[],
    targets: readonly Target[],
    following: ReadonlySet<string>,
  ): Promise<readonly Placed[]> {
    // An update is judged from the group rows it names and never reads history: every placed
    // group's row carries what admission reads of it.
    const admitted = await this.#quick(field, kind, frames, following);
    if ("unknown" in admitted)
      throw hostedError("EMBEDDED_INVARIANT", "A placed group's row cannot answer admission.");
    if ("deferred" in admitted) throw this.#deferred(targets);
    if ("refused" in admitted) throw inadmissible(admitted.refused);
    return admitted.placed;
  }

  /**
   * An update judged from the rows it names, with the stored context branches judging opens
   * loaded as it opens them.
   */
  async #quick(
    field: Field,
    kind: MergeEffect["kind"],
    frames: readonly Frame[],
    following: ReadonlySet<string>,
  ) {
    const rows = await Rows.open(this.ctx, field, await this.#fields.canonical(field), frames);
    return await rows.nodes.run(() => new Admission(rows, rootKind(kind)).judge(frames, following));
  }

  #deferred(targets: readonly Target[]): ConvexError<Value> {
    // The group stands on an earlier push of its own author that this deployment has not applied.
    // That push is retained at the replica's queue front, so this one is retried behind it.
    return new ConvexError({
      code: "EMBEDDED_REBASE",
      message: "A merge group stands on causal history the deployment has not applied yet.",
      targets: targets.map(({ table, rowId }) => ({ table, rowId })),
    });
  }
}
