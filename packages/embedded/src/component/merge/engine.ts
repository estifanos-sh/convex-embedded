import { WIRE_CHECKPOINT_MAX_BYTES } from "../../contract/generated";
import { record } from "../../lib/record";
import { hex, compareBytes, unhex } from "../../merge/identity.js";

/**
 * A field is its frames and the order they arrived in. Nothing materialized is stored: the value
 * is derived from the groups every time, so a component that received the same groups in a
 * different order still reads the same field.
 */

import { Clock } from "../../merge/clock.js";
import { Checkpoint, Frame, ROOT, ScalarText, Update } from "../../merge/frame.js";
import { sha256 } from "../../merge/hash.js";
import type { Materialized } from "../../merge/materialize.js";
import type { ContainerKind, Group } from "../../merge/model.js";
import { Authored, type AuthoredOperation } from "../../merge/operation.js";
import { Refusal } from "../../merge/refusal.js";
import { State } from "../../merge/state.js";
import type { MergeValue } from "../../merge/value.js";

/** The transport's door into the merge toolkit: what a push or a fold hands the engine. */
export { Update } from "../../merge/frame.js";

export type MergeKind = "text" | "count" | "doc" | "set";

/**
 * The reserved actor for the deterministic seed group.
 *
 * A field can hold a plain value written before it became collaborative. The first edit seeds that
 * value under this fixed actor so every device produces byte-identical seed bytes and the merge
 * dedups them; a per-device actor would make one seed per device.
 */
const SEED_ACTOR = Uint8Array.of(0x73, 0x65, 0x65, 0x64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1);
const ACTOR_BYTES = 16;
const MAX_I64 = 9_223_372_036_854_775_807n;
const MIN_I64 = -9_223_372_036_854_775_808n;

const encoder = new TextEncoder();

const sameBytes = (left: Uint8Array, right: Uint8Array): boolean => compareBytes(left, right) === 0;

/** The sixteen bytes a client declares as its actor; a zero actor is reserved. */
const actor = (actorId: string): Uint8Array | undefined => {
  if (!/^[0-9a-f]{32}$/.test(actorId)) return undefined;
  const bytes = unhex(actorId);
  return bytes.some((byte) => byte !== 0) ? bytes : undefined;
};

/**
 * One plain JSON value as the value currency.
 *
 * The client parses its intents from JSON text, where `1` is an exact integer and `1.0` is a float;
 * the intent reaches the component through Convex, which carries every JSON number as a float64, so
 * the distinction is gone by the time it arrives. An integral number is therefore spelled as the
 * exact integer it reads as, and {@link exact} accepts the float spelling of the same
 * magnitude — the one place the component cannot re-derive the client's bytes exactly.
 */
const mergeValue = (json: unknown): MergeValue => {
  if (json === null || json === undefined) return { kind: "null" };
  if (typeof json === "boolean") return { kind: "boolean", value: json };
  if (typeof json === "string") return { kind: "string", value: json };
  if (typeof json === "bigint") return { kind: "bigint", value: json };
  if (typeof json === "number") {
    if (Number.isInteger(json) && Math.abs(json) <= Number.MAX_SAFE_INTEGER) {
      return { kind: "bigint", value: BigInt(json) };
    }
    const view = new DataView(new ArrayBuffer(8));
    view.setFloat64(0, json, false);
    return { kind: "number", bits: view.getBigUint64(0, false) };
  }
  if (Array.isArray(json)) return { kind: "array", items: json.map(mergeValue) };
  const entries = Object.entries(record(json) ?? {})
    .map(([key, value]) => ({ key, value: mergeValue(value) }))
    // Ordered by the key's raw UTF-8 bytes, because that is the only order the decoder accepts and
    // the order the client's own map gives it.
    .sort((left, right) => compareBytes(encoder.encode(left.key), encoder.encode(right.key)));
  return { kind: "object", entries };
};

/**
 * A value with every integral float spelled as the exact integer it denotes.
 *
 * Admission compares the derived operation's canonical bytes with the candidate's, and this is the
 * one latitude: an integral magnitude may arrive as the exact integer or as the float that denotes
 * it, because the intent that reached the component no longer says which the author used.
 * Everything else — a string, a float with a fraction, a nested shape, every identity — is
 * compared exactly, and the frame it came in was already checked to be the one canonical
 * encoding of itself.
 */
const exact = (value: MergeValue): MergeValue => {
  switch (value.kind) {
    case "number": {
      const view = new DataView(new ArrayBuffer(8));
      view.setBigUint64(0, value.bits, false);
      const number = view.getFloat64(0, false);
      return Number.isInteger(number) ? { kind: "bigint", value: BigInt(number) } : value;
    }
    case "array":
      return { kind: "array", items: value.items.map(exact) };
    case "object":
      return {
        kind: "object",
        entries: value.entries.map(({ key, value: entry }) => ({ key, value: exact(entry) })),
      };
    default:
      return value;
  }
};

/** Whether the candidate is the derived operation, up to the integral-float latitude of `exact`. */
const operationAdmits = (derived: AuthoredOperation, candidate: AuthoredOperation): boolean => {
  const canonical = (operation: AuthoredOperation): Uint8Array =>
    Authored.encode(
      "value" in operation ? { ...operation, value: exact(operation.value) } : operation,
    );
  return sameBytes(canonical(derived), canonical(candidate));
};

const rootKind = (kind: MergeKind): ContainerKind =>
  kind === "doc" ? "map" : kind === "text" ? "text" : kind === "count" ? "count" : "set";

/** The value a field of each kind reads as while it holds nothing. */
const emptyValue = (kind: MergeKind): unknown =>
  kind === "text" ? "" : kind === "count" ? 0 : kind === "set" ? [] : {};

/**
 * The operations that seed a field with the plain value it held before it became collaborative.
 *
 * `null` is a seed the kind cannot carry; an empty list is a value that seeds nothing, which is not
 * a group — a group with an identity and nothing to say would spend a counter to record that.
 */
const seedOperations = (kind: MergeKind, seed: unknown): AuthoredOperation[] | null => {
  if (kind === "text") {
    if (typeof seed !== "string" || seed.length === 0) return [];
    return [{ type: "textInsert", address: null, after: null, text: encoder.encode(seed) }];
  }
  if (kind === "count") {
    if (typeof seed !== "number" || seed === 0 || !Number.isFinite(seed)) return [];
    return [{ type: "countAdd", address: null, delta: saturate(seed) }];
  }
  if (kind === "set") {
    if (!Array.isArray(seed)) return [];
    return seed.map((member) => ({ type: "setAdd", address: null, value: mergeValue(member) }));
  }
  const fields = record(seed);
  if (fields === undefined) return null;
  return Object.entries(fields)
    .sort(([left], [right]) => compareBytes(encoder.encode(left), encoder.encode(right)))
    .map(([key, value]) => ({
      type: "mapAssign",
      address: null,
      key: encoder.encode(key),
      value: mergeValue(value),
    }));
};

/** A count delta crosses as a whole `i64`; the client saturates rather than wrapping. */
const saturate = (value: number): bigint => {
  const exact = BigInt(Math.trunc(value));
  return exact > MAX_I64 ? MAX_I64 : exact < MIN_I64 ? MIN_I64 : exact;
};

type Intent = Record<string, unknown> & { readonly op?: unknown };
/** What a push asks the field to admit: the intent an actor declared for a group of `kind`. */
export type Request = { kind: MergeKind; actorId: string; intent: Intent };

/**
 * A text splice as the causal edit it has to become.
 *
 * The index is resolved against the text as the field currently reads it, and what is authored is
 * "after this scalar" and "retract these scalars" — which is what makes the edit mean the same
 * thing on a peer whose indexes have since moved, and what makes it re-derivable here.
 */
const textSplice = (scalars: readonly string[], intent: Intent): AuthoredOperation[] | null => {
  const index = intent["index"];
  const remove = intent["delete"];
  const insert = intent["insert"];
  if (typeof index !== "number" || typeof remove !== "number" || typeof insert !== "string") {
    return null;
  }
  if (!Number.isInteger(index) || !Number.isInteger(remove) || index < 0 || remove < 0) return null;
  if (index > scalars.length || index + remove > scalars.length) return null;
  const operations: AuthoredOperation[] = [];
  if (remove > 0) {
    const retracted = scalars
      .slice(index, index + remove)
      .flatMap((scalar) => ScalarText.decode(scalar) ?? [])
      // The encoder writes a retraction's identities ascending and refuses a repeat, so the
      // derivation has to name them the same way to be comparable with what arrived.
      .sort(compareBytes);
    if (retracted.length !== remove) return null;
    operations.push({ type: "textRetract", address: null, scalarIds: retracted });
  }
  if (insert.length > 0) {
    const before = index === 0 ? undefined : scalars[index - 1];
    const anchor = before === undefined ? null : ScalarText.decode(before);
    if (anchor === undefined) return null;
    operations.push({
      type: "textInsert",
      address: null,
      after: anchor,
      text: encoder.encode(insert),
    });
  }
  return operations;
};

/**
 * What verification concludes about one pushed group.
 *
 * `deferred` is the third answer: the group stands on work this field has not been given — a leaf
 * names a group it does not hold — so its author's earlier push is still outstanding, and the
 * right response is to wait for that push rather than refuse this one.
 */
export type Verdict = "admitted" | "refused" | "deferred";

/** Raised inside verification where a boolean check finds a missing prefix; never escapes it. */
class DeferredContext extends Error {}

/**
 * A merge field's causal state, as the component holds it while checking or reading one push.
 *
 * `import` takes either one group frame or a checkpoint — the frames it folds, each behind its own
 * length — because the component feeds both through the same door and a checkpoint is exactly the
 * groups it folds rather than a second encoding that could disagree with them.
 */
export class FieldEngine {
  /** Every group this field holds in delivery order: its frame and the group as admitted. */
  #held = new Map<string, { readonly frame: Frame; readonly group: Group }>();
  #clock = new Clock(0n);
  #placed: { groupId: string; height: bigint } | undefined;

  get #groups(): Group[] {
    return [...this.#held.values()].map(({ group }) => group);
  }

  /** Admit a whole update or none of it: the frames land in a fork that replaces this engine. */
  import(bytes: ArrayBuffer): void {
    const frames = Update.frames(Update.decode(FieldEngine.#source(bytes)));
    const working = this.#fork();
    for (const frame of frames) working.#admit(frame);
    this.#adopt(working);
  }

  static #source(bytes: ArrayBuffer): Uint8Array {
    // Copied once, so no retained frame aliases the buffer the caller handed in.
    const source = new Uint8Array(bytes.slice(0));
    if (source.length === 0) throw new Error("merge verification base is empty.");
    return source;
  }

  /**
   * Import a checkpoint together with the clock it was folded with.
   *
   * Replaying a checkpoint re-derives every intermediate context root — 128 hashes per frame —
   * only to rebuild the clock the fold already had. With the snapshot the frames are decoded and
   * placed against the restored clock, and nothing is hashed. The snapshot is trusted only as far
   * as the checkpoint it was stored beside: it must be taken from an engine holding exactly these
   * frames, in this order, which is what {@link exportClock} after a fold guarantees.
   */
  importCheckpoint(bytes: ArrayBuffer, clock: ArrayBuffer | undefined): void {
    if (clock === undefined || this.#held.size !== 0) {
      this.import(bytes);
      return;
    }
    const { frames } = Checkpoint.decode(FieldEngine.#source(bytes));
    const restored = Clock.decode(
      clock,
      frames.map(({ group }) => group.id),
    );
    const epoch = frames[0]?.group.epoch;
    if (epoch !== undefined && restored.epoch.toString() !== epoch) {
      throw new Error("merge checkpoint clock belongs to another epoch.");
    }
    const working = this.#fork();
    for (const frame of frames) working.#admit(frame, restored);
    working.#clock = restored;
    this.#adopt(working);
  }

  /** The clock over every group this field holds, for storing beside {@link snapshot}. */
  exportClock(): ArrayBuffer {
    return this.#clock.encode(this.#groups.map((group) => group.id));
  }

  /** Every group this field holds with the height its context resolved to, in delivery order. */
  groupHeights(): Array<{ groupId: string; height: bigint }> {
    return this.#groups.flatMap((group) => {
      const height = this.#clock.height(group.id);
      return height === undefined ? [] : [{ groupId: group.id, height }];
    });
  }

  /** Every group this field holds, as one self-describing byte string; `null` when empty or past the wire bound. */
  snapshot(): Uint8Array<ArrayBuffer> | null {
    const frames = [...this.#held.values()].map(({ frame }) => frame);
    const bytes = frames.reduce((total, frame) => total + frame.bytes.length + 4, 0);
    if (bytes === 0 || bytes > WIRE_CHECKPOINT_MAX_BYTES) return null;
    return new Checkpoint(frames).encode();
  }

  /**
   * Every active container's observation, not only the root's.
   *
   * A `doc` field's nested containers sit beside the root in this table, so the projection needs
   * the whole of it to resolve the references the root's own entries carry.
   */
  materialized(kind: MergeKind): Materialized {
    return new State({
      epoch: this.#epoch(),
      containers: [{ id: ROOT, kind: rootKind(kind) }],
      groups: this.#groups,
    }).materialize(this.#groups.map((group) => group.id));
  }

  /**
   * This field's one root container, read as the value its kind reads as.
   *
   * A field holding no causal state reads as its kind's empty value rather than as absent: the
   * empty value is what the field holds, not a stand-in for what it does not.
   */
  materialize(kind: MergeKind): unknown {
    if (this.#held.size === 0) return emptyValue(kind);
    const materialized = this.materialized(kind);
    return materialized.has(ROOT) ? materialized.project(ROOT) : emptyValue(kind);
  }

  /**
   * - The frame is canonical. The decoder is the canonicality check — a minimal varint, one
   *   spelling of zero, ordered object keys, ascending scalar identities, a declared length equal
   *   to the frame — so a frame that decodes at all is the only frame that could carry these
   *   operations.
   * - It names the author the client declared. A group names exactly one actor in its prelude and
   *   every operation identity derives from it, so there is no way to smuggle a second peer's work
   *   inside one.
   * - Its identity is unspent. A group whose `(actor, counter)` the field already holds would claim
   *   an identity that names different bytes everywhere else.
   * - It belongs to this epoch, and the causal context it commits to is one this field has stood
   *   in. A root is proven rather than trusted: it is the digest of the clock over what its author
   *   had applied, so only a set this field has actually held can produce it, and a client cannot
   *   claim a context it never had. The one exception is `op: "merge"`, noted where it is taken.
   * - Its operations are exactly the ones the intent authorises, derived here from the same causal
   *   base and the same rules the client authored from. Because the encoding is canonical, equal
   *   operations mean equal bytes — with the single documented latitude in {@link exact}.
   *
   * A structural update (`op: "merge"`) is authored by an application-owned document rather than by
   * an intent this component can replay, so it is admitted on its identity and its declared digest
   * instead.
   */
  async verify(request: Request, candidate: ArrayBuffer): Promise<Verdict> {
    // An intent the derivation cannot author is an intent this group does not carry, so a refusal
    // raised while deriving is the answer rather than a fault: the caller asked whether these bytes
    // are the ones the application authorised, and they are not.
    try {
      return (await this.#admissible(request, candidate)) ? "admitted" : "refused";
    } catch (error) {
      if (error instanceof Refusal) return "refused";
      if (error instanceof DeferredContext) return "deferred";
      throw error;
    }
  }

  async #admissible(request: Request, candidate: ArrayBuffer): Promise<boolean> {
    const bytes = new Uint8Array(candidate);
    const { kind, intent: declared } = request;
    const author = actor(request.actorId);
    if (author === undefined) return false;

    if (declared.op === "merge") {
      if (typeof declared["updateHash"] !== "string") return false;
      if (hex(await sha256(bytes)) !== declared["updateHash"]) return false;
      let frames: readonly Frame[];
      try {
        frames = Update.frames(Update.decode(bytes));
      } catch {
        return false;
      }
      if (frames.length === 0) return false;
      try {
        this.#validateUpdate(kind, frames);
      } catch (error) {
        if (error instanceof DeferredContext) throw error;
        return false;
      }
      // A structural update is authored by an application-owned document rather than by an intent
      // this component can replay, so there is no derivation to compare its root against — the
      // application's declared digest covers the whole update, the roots included, and that is
      // what stands behind it. What the context does have to be is *reachable*: a leaf naming a
      // group this field has never held is an author whose earlier push is still outstanding,
      // and `#validateUpdate` defers that as an unresolved context rather than admitting a group
      // the clock would then hold at a height no replica agrees on.
      if (sameBytes(author, SEED_ACTOR)) return false;
      return frames.every(
        (frame) =>
          frame.group.epoch === this.#epoch() &&
          !this.#held.has(frame.group.id) &&
          sameBytes(author, frame.actor),
      );
    }

    let frame: Frame;
    try {
      frame = Frame.decode(bytes);
    } catch {
      return false;
    }
    if (frame.group.epoch !== this.#epoch()) return false;
    if (this.#held.has(frame.group.id)) return false;

    const working = this.#fork();
    if (declared.op === "initialize") {
      if (working.#held.size !== 0) return false;
      const operations = seedOperations(kind, declared["value"]);
      if (operations === null || operations.length === 0) return false;
      return this.#placedBy(working, working.#authored(SEED_ACTOR, operations, frame));
    }

    const seed = declared["seed"];
    if (seed !== undefined) {
      if (working.#held.size !== 0) return false;
      const seeded = seedOperations(kind, seed);
      if (seeded === null) return false;
      // The client authors the seed as its own group under the reserved actor before it writes, so
      // the derivation has to stand on the same base — the seed decides both the next counter and
      // the scalars a splice index resolves against.
      if (seeded.length > 0) working.#author(SEED_ACTOR, seeded);
    }

    if (sameBytes(author, SEED_ACTOR)) return false;
    const operations = await working.#intentOperations(kind, declared);
    if (operations === null || operations.length === 0) return false;
    return this.#placedBy(working, working.#authored(author, operations, frame));
  }

  #placedBy(working: FieldEngine, admitted: boolean): boolean {
    this.#placed = admitted ? working.#placed : undefined;
    return admitted;
  }

  /**
   * Admit one frame; what it stands on, or `undefined` when its context names work not held.
   * Against a `restored` clock the frame is placed where that clock already placed it.
   */
  #admit(frame: Frame, restored?: Clock): readonly string[] | undefined {
    const { group } = frame;
    if (this.#held.size !== 0 && group.epoch !== this.#epoch()) {
      throw new Error("merge group wire epoch differs from this field.");
    }
    const existing = this.#held.get(group.id);
    if (existing !== undefined) {
      if (!sameBytes(existing.frame.bytes, frame.bytes)) {
        throw new Error("merge group ID names different bytes.");
      }
      return this.#clock.resolve(frame.root, frame.context)?.dependencies;
    }
    if (this.#held.size === 0 && group.epoch !== "0") this.#clock = new Clock(frame.epoch);
    const dependencies =
      restored === undefined
        ? this.#clock.advance(group, frame.root, frame.context)?.dependencies
        : restored.height(group.id) === undefined
          ? undefined
          : frame.context.groupIds;
    this.#held.set(group.id, {
      frame,
      group: dependencies === undefined ? group : { ...group, dependencyGroupIds: dependencies },
    });
    return dependencies;
  }

  #validateUpdate(kind: MergeKind, frames: readonly Frame[]): void {
    const root = rootKind(kind);
    if (
      frames.some((frame) =>
        frame.operations.some(
          (operation) =>
            "address" in operation &&
            operation.address === null &&
            Authored.kind(operation) !== root,
        ),
      )
    )
      throw new Error("merge update root does not match the field kind.");
    const candidate = this.#fork();
    for (const frame of frames) {
      if (candidate.#admit(frame) === undefined && candidate.#clock.missing(frame.context)) {
        throw new DeferredContext();
      }
    }
    candidate.materialized(kind);
  }

  #fork(): FieldEngine {
    const copy = new FieldEngine();
    copy.#held = new Map(this.#held);
    copy.#clock = this.#clock.copy();
    return copy;
  }

  #adopt(working: FieldEngine): void {
    this.#held = working.#held;
    this.#clock = working.#clock;
  }

  /** Author one group into this working copy, so what follows stands on it. */
  #author(actor: Uint8Array, operations: readonly AuthoredOperation[]): void {
    // The seed commits to the clock this working copy holds — the same clock the client's own
    // engine derived it against — so every group standing on the seed resolves here too.
    const { root, context } = this.#clock;
    this.#admit(
      new Frame(
        {
          groupId: groupId(actor, this.#nextCounter(hex(actor))),
          epoch: BigInt(this.#epoch()),
          authorContextRoot: unhex(root),
          authorContext: context.leaves,
        },
        operations,
      ),
    );
  }

  /** Whether the frame is the group these operations, authored by this actor, would have been. */
  #authored(actor: Uint8Array, operations: readonly AuthoredOperation[], frame: Frame): boolean {
    const authored =
      sameBytes(actor, frame.actor) &&
      frame.counter === this.#nextCounter(hex(actor)) &&
      frame.operations.length === operations.length &&
      operations.every((operation, index) => {
        const arrived = frame.operations[index];
        return arrived !== undefined && operationAdmits(operation, arrived);
      });
    if (!authored) return false;
    const context = this.#clock.resolve(frame.root, frame.context);
    if (context !== undefined) {
      this.#placed = { groupId: frame.group.id, height: context.height };
      return true;
    }
    if (this.#clock.missing(frame.context)) throw new DeferredContext();
    return false;
  }

  /** The last admitted candidate's group and the height it resolved to on this field's clock. */
  placed(): { groupId: string; height: bigint } | undefined {
    return this.#placed;
  }

  /**
   * The next counter for one actor: one past the greatest this field has seen it use.
   *
   * Derived from the groups rather than stored, because the groups are what a peer can check, and
   * because a maximum does not depend on the order they arrived in.
   */
  #nextCounter(actor: string): bigint {
    let next = 0n;
    for (const group of this.#groups) {
      if (group.actorId !== actor) continue;
      const counter = BigInt(group.counter) + 1n;
      if (counter > next) next = counter;
    }
    return next;
  }

  #epoch(): string {
    return this.#held.values().next().value?.group.epoch ?? "0";
  }

  async #intentOperations(kind: MergeKind, intent: Intent): Promise<AuthoredOperation[] | null> {
    if (kind === "count" && intent.op === "add") {
      const delta = intent["delta"];
      if (typeof delta !== "number" || !Number.isFinite(delta) || !Number.isInteger(delta)) {
        return null;
      }
      return [{ type: "countAdd", address: null, delta: saturate(delta) }];
    }
    if (kind === "set" && (intent.op === "add" || intent.op === "delete")) {
      const value = mergeValue(intent["value"]);
      return [{ type: intent.op === "add" ? "setAdd" : "setRetract", address: null, value }];
    }
    if (kind === "text" && intent.op === "splice") {
      const root = this.#held.size === 0 ? undefined : this.materialized("text").text(ROOT);
      return textSplice(root?.scalars ?? [], intent);
    }
    return null;
  }
}

const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(ACTOR_BYTES, counter, false);
  return out;
};
