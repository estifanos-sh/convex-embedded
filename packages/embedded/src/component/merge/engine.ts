import { WIRE_CHECKPOINT_MAX_BYTES } from "../../contract/generated";
import { record } from "../../lib/record";
import { SEED_ACTOR, hex, compareBytes, unhex } from "../../merge/identity.js";
import { compareText } from "../../merge/priority.js";
import { hostedError } from "../../lib/error";

/**
 * A field is its frames and the order they arrived in. Nothing materialized is stored: the value
 * is derived from the groups every time, so a component that received the same groups in a
 * different order still reads the same field.
 */

import { Clock, type Context, type Paths } from "../../merge/clock.js";
import {
  Checkpoint,
  Frame,
  ROOT,
  UNSCOPED_LINEAGE,
  Update,
  operationText,
  scalar,
  decodeScalarText,
  encodeScalarText,
} from "../../merge/frame.js";
import type { Materialized } from "../../merge/materialize.js";
import type { InertReason } from "../../merge/binding.js";
import type { ContainerKind, Group } from "../../merge/model.js";
import { type AuthoredOperation, encodeAuthored } from "../../merge/operation.js";
import { type AdmissionCode, Refusal, refuse } from "../../merge/refusal.js";
import type { Boundary, Requirement, RequirementSelector } from "../../merge/requirement.js";
import { State, type Slot, type SlotBoundary } from "../../merge/state.js";
import { nestingOf } from "./depth.js";
import { Admission, type Judged, type Placed } from "./admission.js";
import { type Held, type History, knownOf } from "./history.js";

/** A group this field holds: the history entry, and the frame and group it renders from. */
type Entry = Held & { readonly frame: Frame; readonly group: Group };
import type { MergeValue } from "../../merge/value.js";

/** The transport's door into the merge toolkit: what a push or a fold hands the engine. */
export { Update } from "../../merge/frame.js";

export type MergeKind = "text" | "count" | "doc" | "set";

const SEED = unhex(SEED_ACTOR);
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
    .sort((left, right) => compareText(left.key, right.key));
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
    encodeAuthored(
      "value" in operation ? { ...operation, value: exact(operation.value) } : operation,
    );
  return sameBytes(canonical(derived), canonical(candidate));
};

export const rootKind = (kind: MergeKind): ContainerKind =>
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
/** The scalars one insertion may hold: its last scalar's offset is a 16-bit value of at most 32,767. */
const MAX_INSERTED_SCALARS = 32_768;

/**
 * A text seed as consecutive insertions of the seed group, each anchored after the last scalar of
 * the one before, exactly as the device authors it (`hydrate.rs`), so a long seed is one group.
 */
const textSeed = (text: string): AuthoredOperation[] => {
  const scalars = Array.from(text);
  const operations: AuthoredOperation[] = [];
  let after: Uint8Array | null = null;
  for (
    let start = 0, ordinal = 0;
    start < scalars.length;
    start += MAX_INSERTED_SCALARS, ordinal += 1
  ) {
    const run = scalars.slice(start, start + MAX_INSERTED_SCALARS);
    operations.push({
      type: "textInsert",
      address: null,
      after,
      text: encoder.encode(run.join("")),
    });
    const last = new Uint8Array(27);
    last.set(SEED);
    last[24] = ordinal;
    new DataView(last.buffer).setUint16(25, run.length - 1);
    after = last;
  }
  return operations;
};

const seedOperations = (kind: MergeKind, seed: unknown): AuthoredOperation[] | null => {
  if (kind === "text") {
    if (typeof seed !== "string" || seed.length === 0) return [];
    return textSeed(seed);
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
    .sort(([left], [right]) => compareText(left, right))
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

export type Intent = Record<string, unknown> & { readonly op?: unknown };
/** What a push asks the field to admit: the intent an actor declared for a group of `kind`. */
export type Request = { kind: MergeKind; actorId: string; intent: Intent };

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

/** How a range's members and anchors are spelled: placements for a sequence, scalars for text. */
const spelling = (kind: "sequenceRange" | "textRange") =>
  kind === "sequenceRange" ? operationText : (bytes: Uint8Array) => encodeScalarText(bytes);

const slot = (selector: RequirementSelector): Slot => {
  switch (selector.kind) {
    case "set":
      return { kind: "set", member: scalar(selector.member) };
    case "node":
      return { kind: "node", node: operationText(selector.node) };
    case "element":
      return { kind: "element", element: operationText(selector.element) };
    case "sequenceRange":
    case "textRange": {
      const spell = spelling(selector.kind);
      const boundary = ({ affinity, anchor }: Boundary): SlotBoundary => ({
        affinity,
        anchor: typeof anchor === "string" ? anchor : spell(anchor),
      });
      return { kind: selector.kind, from: boundary(selector.from), to: boundary(selector.to) };
    }
    default:
      return selector;
  }
};

/** Whether the slot's current holders are what the requirement says they must be. */
const satisfied = (requirement: Requirement, holders: readonly string[]): boolean => {
  if (requirement.holds === "members") {
    const spell = spelling(requirement.selector.kind);
    return (
      holders.length === requirement.members.length &&
      requirement.members.every((member, at) => spell(member) === holders[at])
    );
  }
  return requirement.operation === null
    ? holders.length === 0
    : holders.includes(operationText(requirement.operation));
};

/**
 * A merge field's causal state, as the component holds it while checking or reading one push.
 *
 * `import` takes either one group frame or a checkpoint — the frames it folds, each behind its own
 * length — because the component feeds both through the same door and a checkpoint is exactly the
 * groups it folds rather than a second encoding that could disagree with them.
 */
/** One operation a field renders nothing for, named by its identity text. */
export interface Inert {
  readonly operationId: string;
  readonly reason: InertReason;
}

const INERT_ORDER: readonly InertReason[] = [
  "unknownReference",
  "ownershipCycle",
  "limitExceeded",
  "targetNotLive",
  "structuralIdentityNotLive",
  "treeCycle",
  "invalidTextMarkRange",
];

/** `actor:counter:ordinal` in identity-byte order, then the reason in the device's order. */
const compareInert = (left: Inert | undefined, right: Inert): number => {
  if (left === undefined) return -1;
  const [la = "", lc = "0", lo = "0"] = left.operationId.split(":");
  const [ra = "", rc = "0", ro = "0"] = right.operationId.split(":");
  if (la !== ra) return la < ra ? -1 : 1;
  const counter = BigInt(lc) - BigInt(rc);
  if (counter !== 0n) return counter < 0n ? -1 : 1;
  const ordinal = Number(lo) - Number(ro);
  if (ordinal !== 0) return ordinal;
  return INERT_ORDER.indexOf(left.reason) - INERT_ORDER.indexOf(right.reason);
};

export class FieldEngine implements History {
  /**
   * Every group this field holds in delivery order: its frame, the group as admitted, and whether
   * it is withheld — held durably while its context names work this field has not placed, and
   * rendered only once that work arrives.
   */
  #held = new Map<string, Entry>();
  readonly #epoch: bigint;
  readonly #lineage: Uint8Array;
  #clock: Clock;
  #placed: Placed | undefined;
  /** The groups held withheld, so a placement retries only these. */
  #withheld = new Set<string>();
  /**
   * The withheld groups whose context, once every group it names was placed, did not resolve. A
   * refusal claims no identity: a later frame with the same id is judged on its own bytes.
   */
  #refused = new Map<string, AdmissionCode>();

  get #groups(): Group[] {
    return [...this.#held.values()].flatMap(({ group, withheld }) => (withheld ? [] : [group]));
  }

  /**
   * A field is one epoch's history of one lineage: every group it holds names that epoch and the
   * field's canonical lineage key, or is refused.
   */
  constructor(epoch: bigint, lineage: Uint8Array = UNSCOPED_LINEAGE) {
    this.#epoch = epoch;
    this.#lineage = lineage;
    this.#clock = new Clock(epoch);
  }

  get epoch(): string {
    return this.#epoch.toString();
  }

  get lineage(): string {
    return hex(this.#lineage);
  }

  held(groupId: string): Held | undefined {
    return this.#held.get(groupId);
  }

  /** Why this field turned a withheld group away once its context could be judged, if it did. */
  refusal(groupId: string): AdmissionCode | undefined {
    return this.#refused.get(groupId);
  }

  height(groupId: string): bigint | undefined {
    return this.#clock.height(groupId);
  }

  cut(groupId: string): Context | undefined {
    return this.#clock.cut(groupId);
  }

  get paths(): Paths {
    return this.#clock.paths;
  }

  /**
   * Admit a whole update or none of it. Each frame is judged by the same laws a push is; one
   * standing on work not held is withheld rather than refused, because history may arrive in any
   * order. A refusal throws its code and holds nothing.
   */
  import(bytes: ArrayBuffer, kind?: MergeKind): void {
    const frames = Update.decode(FieldEngine.#source(bytes)).frames;
    const judged = this.#judged(
      new Admission(this, kind === undefined ? undefined : rootKind(kind)).judge(
        frames,
        new Set(),
        true,
      ),
    );
    if ("refused" in judged) refuse(judged.refused);
    for (const frame of frames) this.#admit(frame);
  }

  /**
   * Place this field's own durable history without judging it again: every group in it was
   * admitted when it was appended, and rendering holds inert whatever cannot apply.
   */
  replay(bytes: ArrayBuffer): void {
    const frames = Update.decode(FieldEngine.#source(bytes)).frames;
    for (const { group, lineage, bytes: carried } of frames) {
      if (group.epoch !== this.epoch) refuse("foreignEpoch");
      if (!sameBytes(lineage, this.#lineage)) refuse("foreignField");
      const existing = this.#held.get(group.id);
      if (existing !== undefined && !sameBytes(existing.frame.bytes, carried)) {
        throw hostedError("EMBEDDED_INVARIANT", "merge group ID names different bytes.");
      }
    }
    for (const frame of frames) this.#admit(frame);
  }

  /**
   * Judge an update the way a push appends it, without holding it: whole or not at all, with a
   * group standing on work this field has not placed deferred to its author's outstanding push.
   * `following` names the groups the rest of the same atomic request carries, which none of these
   * may stand on.
   */
  admit(
    kind: MergeKind,
    frames: readonly Frame[],
    following: ReadonlySet<string> = new Set(),
  ): Exclude<Judged, { unknown: true }> {
    const admission = new Admission(this, rootKind(kind));
    if (frames.every((frame) => frame.requirements.length === 0)) {
      return this.#judged(admission.judge(frames, following));
    }
    // A requirement speaks about what its group stood on, so each frame is judged after the
    // update's earlier frames and before its own operations.
    const working = this.#fork();
    const placed: Placed[] = [];
    for (const [index, frame] of frames.entries()) {
      const later = new Set(following);
      for (const next of frames.slice(index + 1)) later.add(next.group.id);
      const judged = working.#judged(new Admission(working, rootKind(kind)).judge([frame], later));
      if (!("placed" in judged)) return judged;
      if (judged.placed.length > 0 && !working.#holds(kind, frame)) {
        return { refused: "requirementNotHeld" };
      }
      placed.push(...judged.placed);
      working.#admit(frame);
    }
    return { placed };
  }

  /** Whether every requirement a frame states holds on this field as it stands. */
  #holds(kind: MergeKind, frame: Frame): boolean {
    const groups = this.#groups;
    const state = new State({
      epoch: this.epoch,
      containers: [{ id: ROOT, kind: rootKind(kind) }],
      groups,
    });
    const delivery = groups.map((group) => group.id);
    return frame.requirements.every((requirement) => {
      const holders = state.holders(
        delivery,
        requirement.address === null ? ROOT : operationText(requirement.address),
        slot(requirement.selector),
      );
      return holders !== undefined && satisfied(requirement, holders);
    });
  }

  /** A judgement against this engine, which holds the whole field and so answers every question. */
  #judged(judged: Judged): Exclude<Judged, { unknown: true }> {
    if ("unknown" in judged)
      throw hostedError("EMBEDDED_INVARIANT", "merge field engine left an admission unanswered.");
    return judged;
  }

  static #source(bytes: ArrayBuffer): Uint8Array {
    // Copied once, so no retained frame aliases the buffer the caller handed in.
    const source = new Uint8Array(bytes.slice(0));
    if (source.length === 0) refuse("truncated");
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
      frames.map(({ group, root, context }) => ({ id: group.id, root, context })),
    );
    if (restored.epoch !== this.#epoch) {
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint clock belongs to another epoch.");
    }
    const working = this.#fork();
    for (const frame of frames) working.#admit(frame, restored);
    working.#clock = restored;
    this.#adopt(working);
  }

  /** The clock over every group this field holds, for storing beside {@link snapshot}. */
  exportClock(): ArrayBuffer {
    return this.#clock.encode([...this.#held.keys()]);
  }

  /** Every group this field holds with the height its context resolved to, in delivery order. */
  groupHeights(): Placed[] {
    return [...this.#held.values()].flatMap(({ group, frame, known, withheld }) => {
      const height = withheld ? undefined : this.#clock.height(group.id);
      return height === undefined
        ? []
        : [{ groupId: group.id, height, known, root: frame.root, context: frame.context }];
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
  /**
   * Every operation this field renders nothing for, and why, in the order the device lists it: by
   * identity bytes, then reason.
   */
  inert(kind: MergeKind): readonly Inert[] {
    const ids = this.#groups.map((group) => group.id);
    const state = new State({
      epoch: this.epoch,
      containers: [{ id: ROOT, kind: rootKind(kind) }],
      groups: this.#groups,
    });
    const entries: Inert[] = [
      ...state.dormant(ids).map((operationId): Inert => ({ operationId, reason: "targetNotLive" })),
      ...state.discarded(ids),
      ...state
        .materialize(ids)
        .inert(ROOT)
        .map(({ containerId, reason }): Inert => ({ operationId: containerId, reason })),
    ];
    return entries
      .toSorted(compareInert)
      .filter((entry, index, all) => index === 0 || compareInert(all[index - 1], entry) !== 0)
      .map((entry) => Object.freeze(entry));
  }

  materialized(kind: MergeKind): Materialized {
    return new State({
      epoch: this.epoch,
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

    let frame: Frame;
    try {
      frame = Frame.decode(bytes);
    } catch {
      return false;
    }
    if (frame.group.epoch !== this.epoch) return false;
    if (!sameBytes(frame.lineage, this.#lineage)) return false;
    if (this.#held.has(frame.group.id)) return false;
    // A derived group states no requirement: the server authors it, so a candidate carrying one is
    // not the group the intent authorises.
    if (frame.requirements.length > 0) return false;

    const working = this.#fork();
    if (declared.op === "initialize") {
      if (working.#held.size !== 0) return false;
      const operations = seedOperations(kind, declared["value"]);
      if (operations === null || operations.length === 0) return false;
      return this.#placedBy(working, working.#authored(SEED, operations, frame));
    }

    const seed = declared["seed"];
    if (seed !== undefined) {
      if (working.#held.size !== 0) return false;
      const seeded = seedOperations(kind, seed);
      if (seeded === null) return false;
      // The client authors the seed as its own group under the reserved actor before it writes, so
      // the derivation has to stand on the same base — the seed decides both the next counter and
      // the scalars a splice index resolves against.
      if (seeded.length > 0) working.#author(SEED, seeded);
    }

    if (sameBytes(author, SEED)) return false;
    const operations = await working.#intentOperations(kind, declared);
    if (operations === null || operations.length === 0) return false;
    return this.#placedBy(working, working.#authored(author, operations, frame));
  }

  #placedBy(working: FieldEngine, admitted: boolean): boolean {
    this.#placed = admitted ? working.#placed : undefined;
    return admitted;
  }

  /**
   * Place one frame, or hold it withheld while its context names work not placed. Against a
   * `restored` clock the frame is placed where that clock already placed it. Each placement may
   * complete a withheld group's context, so those are retried until none more resolve.
   */
  #admit(frame: Frame, restored?: Clock): void {
    const { group } = frame;
    if (group.epoch !== this.epoch) refuse("foreignEpoch");
    if (!sameBytes(frame.lineage, this.#lineage)) refuse("foreignField");
    const existing = this.#held.get(group.id);
    if (existing !== undefined) {
      if (!sameBytes(existing.frame.bytes, frame.bytes)) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge group ID names different bytes.");
      }
      return;
    }
    this.#refused.delete(group.id);
    const dependencies =
      restored === undefined
        ? this.#clock.advance(group, frame.root, frame.context)?.dependencies
        : restored.height(group.id) === undefined
          ? undefined
          : frame.context.groupIds;
    this.#held.set(group.id, {
      known: knownOf(frame, nestingOf(group, this).creates),
      frame,
      group: dependencies === undefined ? group : { ...group, dependencyGroupIds: dependencies },
      withheld: dependencies === undefined,
    });
    if (dependencies === undefined) {
      this.#withheld.add(group.id);
      return;
    }
    if (restored === undefined && this.#withheld.size > 0) this.#release();
  }

  #release(): void {
    let released = true;
    while (released) {
      released = false;
      for (const id of this.#withheld) {
        const frame = this.#held.get(id)?.frame;
        if (frame === undefined || this.#clock.missing(frame.context)) continue;
        const context = this.#clock.advance(frame.group, frame.root, frame.context);
        if (context === undefined) {
          // Every group the context names is placed at a height that never moves, so a context
          // that does not resolve now never will: `crates/merge/src/engine/fold.rs` refuses it too.
          this.#held.delete(id);
          this.#withheld.delete(id);
          this.#refused.set(id, "contextMismatch");
          continue;
        }
        const group = { ...frame.group, dependencyGroupIds: context.dependencies };
        const known = knownOf(frame, nestingOf(frame.group, this).creates);
        this.#held.set(id, { known, frame, group, withheld: false });
        this.#withheld.delete(id);
        released = true;
      }
    }
  }

  #fork(): FieldEngine {
    const copy = new FieldEngine(this.#epoch, this.#lineage);
    copy.#held = new Map(this.#held);
    copy.#clock = this.#clock.copy();
    copy.#withheld = new Set(this.#withheld);
    copy.#refused = new Map(this.#refused);
    return copy;
  }

  #adopt(working: FieldEngine): void {
    this.#held = working.#held;
    this.#clock = working.#clock;
    this.#withheld = working.#withheld;
    this.#refused = working.#refused;
  }

  /** Author one group into this working copy, so what follows stands on it. */
  #author(actor: Uint8Array, operations: readonly AuthoredOperation[]): Frame {
    // The seed commits to the clock this working copy holds — the same clock the client's own
    // engine derived it against — so every group standing on the seed resolves here too.
    const authored = FieldEngine.frame(
      this.#clock,
      this.#lineage,
      actor,
      this.#nextCounter(hex(actor)),
      operations,
    );
    this.#admit(authored);
    return authored;
  }

  /**
   * The group `operations` author as `actor` at `counter`, standing on the whole of `clock`: what
   * this engine authors from its own clock, and a hosted job from the one its field stores.
   */
  static frame(
    clock: Clock,
    lineage: Uint8Array,
    actor: Uint8Array,
    counter: bigint,
    operations: readonly AuthoredOperation[],
  ): Frame {
    const { root, context } = clock;
    return new Frame(
      {
        groupId: groupId(actor, counter),
        epoch: clock.epoch,
        authorContextRoot: unhex(root),
        lineage,
        authorContext: context.leaves,
      },
      operations,
    );
  }

  /**
   * The group `intent` authors under `actor` at its next counter, standing on everything this
   * field holds, or `undefined` for an intent that authors nothing. This engine is left as it was:
   * the group is placed only when the caller commits it through admission.
   */
  async author(kind: MergeKind, actor: Uint8Array, intent: Intent): Promise<Frame | undefined> {
    const working = this.#fork();
    const operations = await working.#intentOperations(kind, intent);
    if (operations === null || operations.length === 0) return undefined;
    return working.#author(actor, operations);
  }

  /** The next counter `actor` authors at on this field. */
  counter(actor: Uint8Array): bigint {
    return this.#nextCounter(hex(actor));
  }

  /**
   * The group `operations` author under `actor` at its next counter, standing on everything this
   * field holds. This engine is left as it was, as {@link author} leaves it.
   */
  authored(actor: Uint8Array, operations: readonly AuthoredOperation[]): Frame {
    return this.#fork().#author(actor, operations);
  }

  /** The last scalar the text root renders, or `null` for an empty text. */
  last(): Uint8Array | null {
    const scalars =
      this.#held.size === 0 ? [] : (this.materialized("text").text(ROOT)?.scalars ?? []);
    const last = scalars.at(-1);
    return last === undefined ? null : (decodeScalarText(last) ?? null);
  }

  /** Whether the frame is the group these operations, authored by this actor, would have been. */
  #authored(actor: Uint8Array, operations: readonly AuthoredOperation[], frame: Frame): boolean {
    const authored =
      sameBytes(actor, frame.actor) &&
      frame.counter === this.#nextCounter(hex(actor)) &&
      FieldEngine.carries(operations, frame);
    if (!authored) return false;
    const context = this.#clock.resolve(frame.root, frame.context);
    if (context !== undefined) {
      const known = knownOf(frame, nestingOf(frame.group, this).creates);
      this.#placed = {
        groupId: frame.group.id,
        height: context.height,
        known,
        root: frame.root,
        context: frame.context,
      };
      return true;
    }
    if (this.#clock.missing(frame.context)) throw new DeferredContext();
    return false;
  }

  /** The last admitted candidate's group and the height it resolved to on this field's clock. */
  placed(): Placed | undefined {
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

  /**
   * The operations a count or set intent authors, which no field state decides; `undefined` for
   * an intent whose derivation reads the field (a splice) or stands on a seed, and `null` for an
   * intent that authors nothing.
   */
  static stateless(kind: MergeKind, intent: Intent): AuthoredOperation[] | null | undefined {
    if (intent["seed"] !== undefined) return undefined;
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
    return undefined;
  }

  /** Whether `frame` carries exactly `operations`, compared by their canonical bytes. */
  static carries(operations: readonly AuthoredOperation[], frame: Frame): boolean {
    return (
      frame.requirements.length === 0 &&
      frame.operations.length === operations.length &&
      operations.every((operation, index) => {
        const arrived = frame.operations[index];
        return arrived !== undefined && operationAdmits(operation, arrived);
      })
    );
  }

  async #intentOperations(kind: MergeKind, intent: Intent): Promise<AuthoredOperation[] | null> {
    const stateless = FieldEngine.stateless(kind, { ...intent, seed: undefined });
    if (stateless !== undefined) return stateless;
    if (kind === "text" && intent.op === "splice") {
      const scalars =
        this.#held.size === 0 ? [] : (this.materialized("text").text(ROOT)?.scalars ?? []);
      return await FieldEngine.splice(
        scalars.length,
        async (from, count) => scalars.slice(from, from + count),
        intent,
      );
    }
    return null;
  }

  /**
   * A text splice as the causal edit it has to become, against a text rendering `length` scalars
   * that `read` spells as `op/offset`.
   *
   * The index is resolved against the text as the field currently reads it, and what is authored is
   * "after this scalar" and "retract these scalars" — which is what makes the edit mean the same
   * thing on a peer whose indexes have since moved, and what makes it re-derivable here. It reads
   * only the scalar it anchors after and the ones it removes.
   */
  static async splice(
    length: number,
    read: (from: number, count: number) => Promise<readonly string[]>,
    intent: Intent,
  ): Promise<AuthoredOperation[] | null> {
    const index = intent["index"];
    const remove = intent["delete"];
    const insert = intent["insert"];
    if (typeof index !== "number" || typeof remove !== "number" || typeof insert !== "string") {
      return null;
    }
    if (!Number.isInteger(index) || !Number.isInteger(remove) || index < 0 || remove < 0)
      return null;
    if (index > length || index + remove > length) return null;
    const from = index === 0 || insert.length === 0 ? index : index - 1;
    const window = await read(from, index + remove - from);
    const operations: AuthoredOperation[] = [];
    if (remove > 0) {
      const retracted = window
        .slice(index - from)
        .flatMap((scalar) => decodeScalarText(scalar) ?? [])
        // The encoder writes a retraction's identities ascending and refuses a repeat, so the
        // derivation has to name them the same way to be comparable with what arrived.
        .sort(compareBytes);
      if (retracted.length !== remove) return null;
      operations.push({ type: "textRetract", address: null, scalarIds: retracted });
    }
    if (insert.length > 0) {
      const before = index === 0 ? undefined : window[0];
      const anchor = before === undefined ? null : decodeScalarText(before);
      if (anchor === undefined) return null;
      operations.push({
        type: "textInsert",
        address: null,
        after: anchor,
        text: encoder.encode(insert),
      });
    }
    return operations;
  }
}

export const groupId = (actor: Uint8Array, counter: bigint): Uint8Array => {
  const out = new Uint8Array(24);
  out.set(actor);
  new DataView(out.buffer).setBigUint64(ACTOR_BYTES, counter, false);
  return out;
};
