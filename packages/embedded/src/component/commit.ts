import { ConvexError, type Infer, type Value } from "convex/values";

import { hostedError } from "../lib/error";
import { bytesHash } from "../lib/hash";
import { internal } from "./_generated/api";
import { Ledger } from "./ledger";
import { Effects } from "./merge/effect";
import { SEED_ACTOR, hex, unhex, hostedWriter, hostedActor } from "../merge/identity";
import { inadmissible } from "../merge/inadmissible";
import { ADMISSION_CODES, Refusal } from "../merge/refusal";
import { Admission, type Placed } from "./merge/admission";
import { Rows } from "./merge/rows";
import { Slots } from "./merge/slots";
import { fits } from "../merge/limits";
import { Edit } from "./merge/edit";
import { FieldEngine, Update, groupId, rootKind } from "./merge/engine";
import { Frame } from "../merge/frame";
import { FOLD_EVERY_HEIGHT, FOLD_GROUP_OPERATIONS, Fields, type Tail } from "./merge/field";
import { Arena } from "./merge/arena";
import { Projection } from "./merge/projection";
import type { AuthoredOperation } from "../merge/operation";
import type {
  authorRequestValidator,
  authoredValidator,
  commitRequestValidator,
  editRequestValidator,
  editedValidator,
  mergeEffectValidator,
  settlementValidator,
} from "./model";
import { Revisions } from "./revision";
import type { Doc, Id, MutationCtx } from "./server";
import { MAX_MATERIALIZE_FIELDS, MAX_ROWS, MAX_SOURCE_EFFECTS } from "./bounds";

type Field = Doc<"fields">;
type Request = Infer<typeof commitRequestValidator>;
type Settlement = Infer<typeof settlementValidator>;
type MergeEffect = Infer<typeof mergeEffectValidator>;
type AuthorRequest = Infer<typeof authorRequestValidator>;
type Authored = Infer<typeof authoredValidator>;
type EditRequest = Infer<typeof editRequestValidator>;
type Edited = Infer<typeof editedValidator>;
type Target = { table: string; rowId: string };
type Witnesses = Extract<
  Extract<Request, { kind: "apply" }>["verification"],
  { kind: "ready" }
>["witnesses"];

const MAX_MERGE_PAYLOAD_BYTES = 1_048_576;
const MAX_WITNESS_TAIL = 256;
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
  readonly #ledger: Ledger<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#fields = new Fields(ctx);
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
      for (const insert of request.settlement.inserts) {
        await this.#fields.insert(insert, request.settlement.mutationId);
      }
      if (request.verification.kind === "unsupported") {
        throw new ConvexError({
          code: "EMBEDDED_UNSUPPORTED_WITNESS",
          message: "The carried range witness cannot be reproduced by the current server.",
        });
      }
      if (request.verification.kind === "conflict") {
        throw new ConvexError({
          code: "EMBEDDED_CONFLICT",
          message: "An authoritative plain read changed after the local mutation ran.",
          targets: request.verification.targets,
          ...(request.verification.reason === undefined
            ? {}
            : { reason: request.verification.reason }),
        });
      }
      const targets = request.changes.map(({ table, rowId }) => ({ table, rowId }));
      await this.#witness(
        new Set(request.merge.map((effect) => effect.actorId)),
        request.verification.witnesses,
        targets,
      );
      await this.#fields.detach(request.changes.filter((change) => change.op === "del"));
      const folds = new Map<Id<"fields">, { fieldId: Id<"fields">; epoch: number }>();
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
        );
        fields.set(key, Promise.resolve(written.field));
        if (written.fold)
          folds.set(written.field._id, { fieldId: written.field._id, epoch: written.field.epoch });
      }
      for (const fold of folds.values()) {
        await this.ctx.scheduler.runAfter(0, internal.protocol.fold, fold);
      }
    }
    const revisions =
      request.kind === "failure"
        ? await this.#revisions(request.settlement, request.revisions)
        : [];
    const settlement: Settlement = {
      ...request.settlement,
      revisions: [...request.settlement.revisions, ...revisions],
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
   * Author one group for a hosted job or bot, which has no device: the intent is derived into a
   * group under the field epoch's hosted writer, standing on everything the field holds, and
   * placed through the same admission as a device's group, all in this transaction. The action
   * key is the group's effect id, so a retry answers the group it already applied.
   */
  async author(request: AuthorRequest): Promise<Authored> {
    if (request.action.length === 0 || request.action.length > 256) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A hosted action key must hold 1-256 characters.",
      );
    }
    const at = { table: request.table, rowId: request.rowId, field: request.field };
    const found = await this.#fields.read(at);
    if (found && (found.kind !== request.kind || found.detached)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind or epoch does not match the active field.",
      );
    }
    const epoch = found?.epoch ?? (await this.#fields.epoch(at)) ?? 0;
    const actorId = await hostedWriter(at, epoch);
    const effectId = `hosted:${request.action}`;
    const prior = found ? await this.#effects.read(found, effectId) : null;
    if (prior) {
      if (JSON.stringify(prior.intent) !== JSON.stringify(request.intent)) {
        throw new ConvexError({
          code: "EMBEDDED_MUTATION_ID_REUSE",
          message: "A hosted action key was reused for a different intent.",
          priorOutcome: "applied",
        });
      }
      const { group } = Frame.decode(new Uint8Array(prior.bytes));
      return { groupId: group.id, actorId, counter: group.counter, applied: false };
    }
    let authored: { frame: Frame; operations?: readonly AuthoredOperation[] } | undefined;
    try {
      authored = await this.#authored(found, at, epoch, actorId, request);
    } catch (error) {
      if (error instanceof Refusal) throw inadmissible("intentMismatch");
      throw error;
    }
    if (authored === undefined) throw inadmissible("intentMismatch");
    const payload = authored.frame.bytes.slice().buffer;
    const written = await this.#write(
      {
        effectId,
        actorId,
        ...at,
        kind: request.kind,
        paged: found?.paged === true,
        payload,
        hash: await bytesHash(payload),
        intent: request.intent,
      },
      0,
      undefined,
      [],
      found,
      new Set(),
      authored.operations,
    );
    if (written.fold) {
      await this.ctx.scheduler.runAfter(0, internal.protocol.fold, {
        fieldId: written.field._id,
        epoch: written.field.epoch,
      });
    }
    const { group } = authored.frame;
    return { groupId: group.id, actorId, counter: group.counter, applied: true };
  }

  /**
   * Author the edits a mutation no device ran made to one field, as the field epoch's hosted
   * writer, standing on everything the field holds, and place the group through the same admission
   * as a device's, all in the mutation's transaction. The group's id is its effect's, so nothing
   * but the mutation committing it once makes it land.
   */
  async edit(request: EditRequest): Promise<Edited> {
    const at = { table: request.table, rowId: request.rowId, field: request.field };
    const found = await this.#fields.read(at);
    if (found && found.kind !== request.kind) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind does not match the active field.",
      );
    }
    if (found?.detached) throw inadmissible("targetNotLive");
    const epoch = found?.epoch ?? (await this.#fields.epoch(at)) ?? 0;
    const actorId = await hostedWriter(at, epoch);
    const frame = await this.#edited(found, at, epoch, unhex(actorId), request);
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    const written = await this.#write(
      {
        effectId: `hosted:${frame.group.id}`,
        actorId,
        ...at,
        kind: request.kind,
        paged: found?.paged === true,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
      0,
      undefined,
      [],
      found,
      new Set(),
    );
    if (written.fold) {
      await this.ctx.scheduler.runAfter(0, internal.protocol.fold, {
        fieldId: written.field._id,
        epoch: written.field.epoch,
      });
    }
    return {
      groupId: frame.group.id,
      actorId,
      counter: frame.counter.toString(),
      update: payload,
    };
  }

  /**
   * The group an edit authors. It stands on the field's stored clock and reads the text's last
   * rendered scalar from its projection when it inserts at the root's end; the field is folded
   * only where neither answers.
   */
  async #edited(
    found: Field | null,
    at: { table: string; rowId: string; field: string },
    epoch: number,
    actor: Uint8Array,
    request: EditRequest,
  ): Promise<Frame> {
    const root = rootKind(request.kind);
    if (found !== null) {
      const tail = await this.#fields.tail(found);
      const clock = await this.#fields.clock(found, tail);
      if (clock !== undefined) {
        const held = clock.context.leaves.find((leaf) => sameActor(leaf.actor, actor));
        const counter = held === undefined ? 0n : held.counter + 1n;
        const operations = await Edit.compile(
          request.plan,
          groupId(actor, counter),
          root,
          async () =>
            (await (await Projection.open(this.ctx, found, tail))?.last()) ??
            (await this.#fields.fold(found)).engine.last(),
        );
        return FieldEngine.frame(
          clock,
          unhex(await this.#fields.canonical(found)),
          actor,
          counter,
          operations,
        );
      }
    }
    const engine = found
      ? (await this.#fields.fold(found)).engine
      : new FieldEngine(BigInt(epoch), unhex(await this.#fields.canonical(at)));
    const operations = await Edit.compile(
      request.plan,
      groupId(actor, engine.counter(actor)),
      root,
      async () => engine.last(),
    );
    return engine.authored(actor, operations);
  }

  /**
   * The group a job's intent authors, and the operations it carries when they were derived without
   * folding. A count or set intent authors the same operations whatever the field holds, and a
   * splice reads only the scalars it names from the field's text projection, so either stands on
   * the field's stored clock and never reads its history; the field is folded only where the
   * projection cannot answer.
   */
  async #authored(
    found: Field | null,
    at: { table: string; rowId: string; field: string },
    epoch: number,
    actorId: string,
    request: AuthorRequest,
  ): Promise<{ frame: Frame; operations?: readonly AuthoredOperation[] } | undefined> {
    const actor = unhex(actorId);
    const stateless = FieldEngine.stateless(request.kind, request.intent);
    if (stateless === null || stateless?.length === 0) return undefined;
    if (found !== null) {
      const tail = await this.#fields.tail(found);
      const operations =
        stateless ?? (await this.#spliced(found, request.kind, request.intent, tail));
      if (operations === null || operations?.length === 0) return undefined;
      const clock = operations === undefined ? undefined : await this.#fields.clock(found, tail);
      if (operations !== undefined && clock !== undefined) {
        const held = clock.context.leaves.find((leaf) => hex(leaf.actor) === actorId);
        const frame = FieldEngine.frame(
          clock,
          unhex(await this.#fields.canonical(found)),
          actor,
          held === undefined ? 0n : held.counter + 1n,
          operations,
        );
        return { frame, operations };
      }
    }
    const engine = found
      ? (await this.#fields.fold(found)).engine
      : new FieldEngine(BigInt(epoch), unhex(await this.#fields.canonical(at)));
    const frame = await engine.author(request.kind, actor, request.intent);
    return frame === undefined ? undefined : { frame };
  }

  /**
   * The operations a splice intent authors against the field's text projection: `null` for an
   * intent that authors nothing, `undefined` for any other intent or where the projection cannot
   * answer, which the folded field then does.
   */
  async #spliced(
    field: Field,
    kind: MergeEffect["kind"],
    intent: MergeEffect["intent"] | AuthorRequest["intent"],
    tail?: Tail,
  ): Promise<AuthoredOperation[] | null | undefined> {
    if (
      kind !== "text" ||
      intent.op !== "splice" ||
      ("seed" in intent && intent.seed !== undefined)
    )
      return undefined;
    return await (await Projection.open(this.ctx, field, tail))?.splice(intent);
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
    for (const [ordinal, insert] of request.settlement.inserts.entries()) {
      if (insert.ordinal !== ordinal) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge settlement insert ordinals must match their array positions.",
        );
      }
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
   * by an author other than the commit's own, or changed epoch, or appeared where the replica
   * saw none.
   */
  async #witness(
    authors: ReadonlySet<string>,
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
      const holds = active
        ? active.epoch === witness.epoch && (await this.#holds(active, witness.cursor, authors))
        : witness.genesis;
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

  async #holds(
    field: Field,
    cursor: string | undefined,
    authors: ReadonlySet<string>,
  ): Promise<boolean> {
    const floor = cursor === undefined ? undefined : Effects.decode(cursor);
    if (cursor !== undefined && floor === undefined) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge cursor is not a commit timestamp.");
    }
    const actors = await this.#effects.actors(field, floor, MAX_WITNESS_TAIL);
    if (actors === undefined) return false;
    return [...actors].every((actor) => actor === SEED_ACTOR || authors.has(actor));
  }

  async #write(
    effect: MergeEffect,
    ordinal: number,
    settlement: Request["settlement"] | undefined,
    targets: readonly Target[],
    found: Field | null,
    following: ReadonlySet<string>,
    derived?: readonly AuthoredOperation[],
  ): Promise<{ fold: boolean; field: Field }> {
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
    // `paged` and `kind` come from the schema-bound push artifact whose runtime digest this
    // protocol verified; the first effect fixes both on the field row and later effects may not
    // change either.
    if (found && (found.kind !== effect.kind || (found.paged === true) !== effect.paged)) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind, storage, or epoch does not match the active field.",
      );
    }
    // A deleted row's field is detached: its root is no longer live, so an append is refused in
    // the one refusal vocabulary rather than failing untyped, and its history stays as it was.
    if (found?.detached) throw inadmissible("targetNotLive");
    const field =
      found ??
      (await this.#fields.create(effect, effect.kind, (await this.#fields.epoch(effect)) ?? 0, {
        slots: true,
        paged: effect.paged,
      }));
    // The lineage, the prior effect, and the placement are independent reads of one field. A
    // replayed effect is settled from `prior` alone: its placement against a clock that already
    // holds it is not consulted, so that outcome is held, not thrown.
    const [, prior, placement] = await Promise.all([
      this.#fields.lineage(effect, field.epoch, settlement),
      this.#effects.read(field, effect.effectId),
      this.#place(field, effect, targets, following, derived).then(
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
      return { fold: false, field };
    }
    if (!("groups" in placement)) throw placement.error;
    const slots = await Slots.plan(this.ctx, field, effect.payload, placement.groups);
    // Rows bound the projection from above; only a field they cannot clear is measured exactly. A
    // paged field is never projected into its row, so no projection bound applies to it.
    if (field.paged !== true && slots instanceof Slots && !slots.within) {
      const folded = await this.#fields.fold(field);
      folded.engine.replay(effect.payload);
      if (!fits(folded.engine.materialize(effect.kind))) throw inadmissible("limitExceeded");
    }
    await this.#effects.write(field, effect, ordinal, placement.groups);
    if (slots === "unrecorded")
      await this.ctx.db.patch("fields", field._id, { slotsEpoch: undefined });
    else await slots?.write(this.ctx);
    const work = new Map(
      groupFrames(effect.payload).map((frame) => [frame.group.id, Arena.work(frame)]),
    );
    return {
      fold: placement.groups.some(
        (group) =>
          group.height % FOLD_EVERY_HEIGHT === 0n ||
          (work.get(group.groupId) ?? group.known.operations.length) >= FOLD_GROUP_OPERATIONS,
      ),
      field,
    };
  }

  /**
   * Place an effect's groups on the field's clock. An intent-derived group is re-derived against
   * the field's folded state. A structural update — one the application authorized by digest — is
   * judged by the field's admission against the rows it names, and against the folded field only
   * when a law must render history.
   */
  async #place(
    field: Field,
    effect: MergeEffect,
    targets: readonly Target[],
    following: ReadonlySet<string>,
    derived?: readonly AuthoredOperation[],
  ): Promise<readonly Placed[]> {
    if (effect.intent.op !== "merge") {
      const stateless = FieldEngine.stateless(effect.kind, effect.intent);
      if (stateless !== undefined) {
        // A count or set intent authors the same operations whatever the field holds, so its bytes
        // are checked against the derivation and placed like any structural group, by the rows
        // they name rather than the field's history.
        if (effect.actorId === SEED_ACTOR) throw inadmissible("actorMismatch");
        let frame;
        try {
          frame = Frame.decode(new Uint8Array(effect.payload));
        } catch (error) {
          const code = ADMISSION_CODES.find(
            (known) => error instanceof Refusal && known === error.code,
          );
          if (code === undefined) throw error;
          throw inadmissible(code);
        }
        if (frame.group.actorId !== effect.actorId) throw inadmissible("actorMismatch");
        if (stateless === null || !FieldEngine.carries(stateless, frame)) {
          throw inadmissible("intentMismatch");
        }
        return await this.#admit(field, effect.kind, [frame], targets, following);
      }
      const spliced =
        effect.actorId === SEED_ACTOR
          ? undefined
          : (derived ?? (await this.#spliced(field, effect.kind, effect.intent)));
      const carried = spliced ? await this.#carried(field, effect, spliced, following) : undefined;
      if (carried !== undefined) return carried;
      const initialize = effect.intent.op === "initialize";
      // A seeded or initializing intent stands only on an empty field, which one row answers.
      if (
        (initialize || ("seed" in effect.intent && effect.intent.seed !== undefined)) &&
        (await this.#fields.occupied(field))
      ) {
        throw inadmissible("intentMismatch");
      }
      const folded = await this.#fields.fold(field);
      if (initialize && (folded.checkpoint !== undefined || folded.tail !== 0)) {
        throw inadmissible("intentMismatch");
      }
      const verdict = await folded.engine.verify(
        { kind: effect.kind, actorId: effect.actorId, intent: effect.intent },
        effect.payload,
      );
      if (verdict === "refused") throw inadmissible("intentMismatch");
      if (verdict === "deferred") throw this.#deferred(targets);
      const placed = folded.engine.placed();
      if (placed === undefined) {
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "merge intent-derived group was admitted without a placement.",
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

  /**
   * A group placed by the rows it names when its bytes carry exactly `operations`, as the folded
   * field would place it; `undefined` for anything else, which the folded field then judges, so
   * every refusal keeps the code the fold gives it.
   */
  async #carried(
    field: Field,
    effect: MergeEffect,
    operations: readonly AuthoredOperation[],
    following: ReadonlySet<string>,
  ): Promise<readonly Placed[] | undefined> {
    let frame: Frame;
    try {
      frame = Frame.decode(new Uint8Array(effect.payload));
    } catch {
      return undefined;
    }
    if (frame.group.actorId !== effect.actorId || !FieldEngine.carries(operations, frame)) {
      return undefined;
    }
    const judged = new Admission(
      await Rows.open(this.ctx, field, await this.#fields.canonical(field), [frame]),
      rootKind(effect.kind),
    ).judge([frame], following);
    return "placed" in judged ? judged.placed : undefined;
  }

  async #admit(
    field: Field,
    kind: MergeEffect["kind"],
    frames: readonly Frame[],
    targets: readonly Target[],
    following: ReadonlySet<string>,
  ): Promise<readonly Placed[]> {
    // An update is judged from the rows it names and never reads history: its structure from the
    // group rows, and a map or cell requirement from the slot rows. What rows cannot answer — a
    // requirement they do not index, or a group a restore placed — is judged on the folded field.
    const required = frames.some((frame) => frame.requirements.length > 0);
    const slots = new Slots(this.ctx, field);
    const quick =
      required && !slots.answerable
        ? { unknown: true as const }
        : new Admission(
            await Rows.open(this.ctx, field, await this.#fields.canonical(field), frames),
            rootKind(kind),
          ).judge(frames, following);
    if (required && "placed" in quick) {
      const verdict = await slots.judge(rootKind(kind), frames, quick.placed);
      if (verdict === "notHeld") throw inadmissible("requirementNotHeld");
      if (verdict === "held") return quick.placed;
    }
    const admitted =
      "unknown" in quick || required
        ? (await this.#fields.fold(field)).engine.admit(kind, frames, following)
        : quick;
    if ("deferred" in admitted) throw this.#deferred(targets);
    if ("refused" in admitted) throw inadmissible(admitted.refused);
    return admitted.placed;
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

  /** Retain the rows a failed mutation displaced, one revision group per commit. */
  async #revisions(
    settlement: { outcome: Settlement["outcome"] },
    revisions: readonly (
      | { content: "value"; table: string; rowId: string; value: unknown }
      | { content: "deleted"; table: string; rowId: string }
    )[],
  ): Promise<Array<{ table: string; rowId: string; revId: string }>> {
    if (revisions.length === 0) return [];
    if (settlement.outcome !== "conflict" && settlement.outcome !== "rejected") {
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "Only conflict or rejection settlements may retain revisions.",
      );
    }
    const groupId = crypto.randomUUID();
    const retained: Array<{ table: string; rowId: string; revId: string }> = [];
    const store = new Revisions(this.ctx);
    for (const revision of revisions) {
      const { revId } = await store.create({
        table: revision.table,
        rowId: revision.rowId,
        ...(revision.content === "value" ? { value: revision.value } : {}),
        deleted: revision.content === "deleted",
        origin: settlement.outcome,
        idempotent: true,
        groupId,
        snapshots: [],
      });
      retained.push({ table: revision.table, rowId: revision.rowId, revId });
    }
    return retained;
  }
}

function sameActor(left: Uint8Array, right: Uint8Array): boolean {
  return left.length === right.length && left.every((byte, index) => byte === right[index]);
}
