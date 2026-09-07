/**
 * The durable local writer: where an actor and its group counters come from.
 *
 * An actor names one independently writing field session — not a user, a device, or a login. Two
 * things make it durable rather than incidental. A counter is reserved before any output authored
 * under it can be observed, so a crash mid-authoring leaves a permanent gap rather than a counter
 * that two different groups could claim; and reopening recovers the actor rather than minting a
 * fresh one, so a reload does not manufacture a new writer head on every page load
 * (`law:crdt-v1-no-session-retirement`).
 *
 * Nothing here is ever retired. Time, inactivity, acknowledgement, and eviction cannot prove that
 * unseen authored work no longer exists, so an actor's binding and its terminal group identities
 * stay for the field's whole lineage.
 */

import { concat, hex } from "./identity.js";

const RECORD_VERSION = 1;
const ACTOR_BYTES = 16;
/** `law:crdt-identity-v1`: a group counter is a full `u64`, and its maximum is usable once. */
const MAX_COUNTER = 0xffff_ffff_ffff_ffffn;

export type WriterState = "open" | "exhausted";

export type WriterRejection =
  | "exclusiveWriter"
  | "foreignTarget"
  | "nonPriorTarget"
  | "identityConflict"
  | "entropy"
  | "counter"
  | "corrupt";

const MESSAGES: Readonly<Record<WriterRejection, string>> = {
  exclusiveWriter: "writer slot is already open",
  foreignTarget: "target group belongs to another actor",
  nonPriorTarget: "visibility target must be a causal prior",
  identityConflict: "group identity is already occupied",
  entropy: "actor entropy exhausted",
  counter: "actor counter exhausted",
  corrupt: "writer state is corrupt",
};

export class WriterError extends Error {
  constructor(readonly rejection: WriterRejection) {
    super(MESSAGES[rejection]);
    this.name = "WriterError";
  }
}

function refuse(rejection: WriterRejection): never {
  throw new WriterError(rejection);
}

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

/**
 * CRC32 over the record's own bytes.
 *
 * A checksum rather than a digest: this guards against a truncated or torn write, not against an
 * adversary. What it must catch is the state that would be worst to trust — a half-written counter,
 * which would let one counter be handed out twice.
 */
export const crc32 = (bytes: Uint8Array): string => {
  let crc = 0xffff_ffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = crc & 1 ? (crc >>> 1) ^ 0xedb8_8320 : crc >>> 1;
    }
  }
  return ((crc ^ 0xffff_ffff) >>> 0).toString(16).padStart(8, "0");
};

export type WriterRecord = {
  readonly actor: Uint8Array;
  readonly state: WriterState;
  /** The greatest counter this actor has reserved; the next one is this plus one. */
  readonly counter: bigint;
};

export const encodeWriterRecord = (record: WriterRecord): Uint8Array =>
  concat(
    Uint8Array.of(RECORD_VERSION),
    record.actor,
    Uint8Array.of(record.state === "exhausted" ? 1 : 0),
    u64be(record.counter),
  );

export const decodeWriterRecord = (bytes: Uint8Array): WriterRecord => {
  if (bytes.length !== 1 + ACTOR_BYTES + 1 + 8) refuse("corrupt");
  if (bytes[0] !== RECORD_VERSION) refuse("corrupt");
  const state = bytes[1 + ACTOR_BYTES]!;
  if (state > 1) refuse("corrupt");
  // Windowed onto the argument's own range rather than its backing buffer: a `Buffer` is a view
  // into a shared pool, so reading through `.buffer` alone lands at somebody else's bytes.
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return {
    actor: Uint8Array.prototype.slice.call(bytes, 1, 1 + ACTOR_BYTES),
    state: state === 1 ? "exhausted" : "open",
    counter: view.getBigUint64(1 + ACTOR_BYTES + 1, false),
  };
};

export type GroupIdentity = { readonly id: string; readonly operationId: string };

const identity = (actor: Uint8Array, counter: bigint, ordinal = 0): GroupIdentity => ({
  id: `${hex(actor)}:${counter}`,
  operationId: `${hex(actor)}:${counter}:${ordinal}`,
});

export type CrashBoundary =
  | "writerCreate.beforeCommit"
  | "writerCreate.afterCommit"
  | "counterReserve.beforeCommit"
  | "counterReserve.afterCommit"
  | "groupPublish.afterGroupWrite"
  | "groupPublish.afterEnvelopeWrite"
  | "groupPublish.afterCommit";

export type CrashState =
  | "absent"
  | "writer"
  | "counterReusable"
  | "gap"
  | "gapOnly"
  | "exactEnvelope";

/**
 * What survives a crash at each boundary.
 *
 * The asymmetry is deliberate and it all runs one way. Before a counter's reservation commits the
 * counter is still reusable, because nothing authored under it can have been seen. After it commits
 * the counter is spent whether or not anything was authored — a gap, permanently. Publishing a
 * group writes the group and its envelope in one transaction, so a crash part way through leaves
 * the gap and nothing else; only a committed publish leaves the envelope.
 *
 * Reusing a reserved counter would be the one unrecoverable mistake: two different groups under one
 * identity is a fork of the actor's history, and no merge can undo it. A gap costs nothing.
 */
export const crashState = (boundary: CrashBoundary): CrashState => {
  switch (boundary) {
    case "writerCreate.beforeCommit":
      return "absent";
    case "writerCreate.afterCommit":
      return "writer";
    case "counterReserve.beforeCommit":
      return "counterReusable";
    case "counterReserve.afterCommit":
      return "gap";
    case "groupPublish.afterGroupWrite":
    case "groupPublish.afterEnvelopeWrite":
      return "gapOnly";
    case "groupPublish.afterCommit":
      return "exactEnvelope";
  }
};

export type Entropy = { readonly draws: readonly string[]; readonly limit: number };

/**
 * Mint an actor, or fail closed.
 *
 * An all-zero actor is not a valid identity, so a draw that produces one is discarded rather than
 * used. After the draw limit the minting fails rather than falling back to something derived: an
 * actor that was not random is an actor two devices could both produce, and that is a fork waiting
 * to happen.
 */
export const mintActor = (entropy: Entropy): Uint8Array => {
  for (let attempt = 0; attempt < entropy.limit; attempt += 1) {
    const draw = entropy.draws[attempt];
    if (draw === undefined) break;
    const bytes = Uint8Array.from(draw.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));
    if (bytes.length === ACTOR_BYTES && !bytes.every((byte) => byte === 0)) return bytes;
  }
  refuse("entropy");
};

export type Envelope = {
  readonly id: string;
  readonly groupId: string;
  readonly bodyHex: string;
  readonly byteLength: number;
  readonly sha256: string;
};

/**
 * One field's exclusive writer.
 *
 * The slot is exclusive because two open writers on one field would each believe they owned the
 * actor's counter sequence. Concurrency is expressed by a second actor, not by a second holder of
 * the first — which is why opening while one is already open is refused rather than queued.
 */
export class DurableWriter {
  private record: WriterRecord | null = null;
  private open_ = false;
  private readonly groups = new Set<string>();
  private readonly envelopes: Envelope[] = [];
  private corrupt = false;

  /** Open the writer, recovering its actor when one is durably recorded. */
  open(entropy: Entropy): Uint8Array {
    if (this.open_) refuse("exclusiveWriter");
    if (this.corrupt) refuse("corrupt");
    // Recovering rather than minting is what keeps same-actor visibility targets addressable
    // across a reload; a fresh actor per page load would manufacture a frontier head every time.
    if (this.record === null)
      this.record = { actor: mintActor(entropy), state: "open", counter: 0n };
    this.open_ = true;
    return this.record.actor;
  }

  close(): void {
    this.open_ = false;
  }

  get state(): WriterState {
    if (this.record === null) return "open";
    return this.record.state;
  }

  get bytes(): Uint8Array {
    if (this.record === null) refuse("corrupt");
    return encodeWriterRecord(this.record);
  }

  /**
   * Reserve the next counter durably, before anything authored under it can be observed.
   *
   * `u64::MAX` is usable once. Exhausting the sequence is terminal for this actor — the next write
   * needs a new one — rather than wrapping, which would reissue every identity the actor ever had.
   */
  private reserve(): bigint {
    if (this.record === null || !this.open_) refuse("exclusiveWriter");
    if (this.record.state === "exhausted") refuse("counter");
    const counter = this.record.counter;
    this.record =
      counter === MAX_COUNTER
        ? { ...this.record, state: "exhausted", counter }
        : { ...this.record, counter: counter + 1n };
    return counter;
  }

  /** Author one ordinary atomic group. */
  createGroup(): GroupIdentity {
    const counter = this.reserve();
    const group = identity(this.record!.actor, counter);
    if (this.groups.has(group.id)) refuse("identityConflict");
    this.groups.add(group.id);
    return group;
  }

  /**
   * Author one actor-scoped visibility control group.
   *
   * Its authority and its target are both restricted to this actor: a control that could hide
   * another actor's group would let one writer rewrite what its peers had said. The target must
   * also be a causal prior — hiding a group that does not yet exist would be a claim about the
   * future, and revealing it later would change what the control meant.
   */
  assignVisibility(
    targetGroupId: string,
    visible: boolean,
  ): GroupIdentity & { readonly targetGroupId: string; readonly visible: boolean } {
    if (this.record === null || !this.open_) refuse("exclusiveWriter");
    const [targetActor, targetCounter] = targetGroupId.split(":");
    if (targetActor !== hex(this.record.actor)) refuse("foreignTarget");
    if (!this.groups.has(targetGroupId) || BigInt(targetCounter!) >= this.record.counter) {
      refuse("nonPriorTarget");
    }
    const counter = this.reserve();
    return { ...identity(this.record.actor, counter), targetGroupId, visible };
  }

  /** Stage one group's authored bytes for the outbox. */
  publish(groupId: string, bodyHex: string, digest: string): Envelope {
    const bytes = Uint8Array.from(bodyHex.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));
    const envelope: Envelope = {
      id: `envelope-${this.envelopes.length}`,
      groupId,
      bodyHex,
      byteLength: bytes.length,
      sha256: digest,
    };
    this.envelopes.push(envelope);
    return envelope;
  }

  /**
   * Restore into a new epoch.
   *
   * A restore mints a fresh actor rather than continuing the old one. The restored state is a
   * different history, and continuing the counter sequence into it would let two different
   * generations of content share one identity.
   */
  restore(entropy: Entropy): Uint8Array {
    this.record = { actor: mintActor(entropy), state: "open", counter: 0n };
    // Clearing decides nothing today: the new actor differs from the old, so `assignVisibility`
    // already refuses every pre-restore target as foreign. It stays because that reasoning depends
    // on restore always minting, and a later revision that reused an actor across a restore would
    // otherwise silently make old groups addressable again in a generation that never wrote them.
    this.groups.clear();
    return this.record.actor;
  }

  /**
   * Storage was evicted. The writer starts fresh — there is nothing to recover.
   *
   * This is not retirement: the old actor's authored work may still exist somewhere, and its hosted
   * binding stays. What is gone is only this device's ability to continue writing as it.
   */
  evict(): void {
    this.record = null;
    this.open_ = false;
    this.groups.clear();
  }

  /**
   * A corrupt record fails closed and keeps its bytes.
   *
   * Neither half is optional. Continuing would mean guessing a counter, and a guess that lands on
   * one already used forks the actor. Discarding the bytes would destroy the only evidence of what
   * the counter had reached, which is what a repair would need.
   */
  markCorrupt(): void {
    this.corrupt = true;
    this.open_ = false;
  }

  get preservesBytes(): boolean {
    return this.record !== null;
  }
}

export { MAX_COUNTER, MESSAGES };
