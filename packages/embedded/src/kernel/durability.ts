/**
 * One outer mutation carrying CRDT members, metered and admitted.
 *
 * This is the same admission the deployment performs, seen from the side that has to decide what
 * survives. Two things drive every answer. First, the bundle's aggregate cost is derived from its
 * own bytes and checked *before* anything is published, so a bundle that cannot fit is refused
 * whole rather than half-written. Second, an outer settlement is earned by any attempt that reached
 * a verdict — applied or refused — while a nonterminal failure earns nothing, because the client
 * must be free to try again and a settlement would make that a duplicate.
 *
 * The group rows a rejected bundle leaves behind are the subtle part. A semantic rejection settles
 * the members it admitted, because the deployment now has an opinion about those group ids. An
 * application refusal settles none of them: the application spoke before the CRDT layer did, and
 * nothing about those groups was ever decided.
 */

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "./codec.js";

export type Limits = {
  readonly membersPerBundle: number;
  readonly bodyBytesPerBundle: number;
  readonly distinctContainersPerBundle: number;
};

export type Metrics = {
  readonly members: number;
  readonly bodyBytes: number;
  readonly distinctContainers: number;
};

export type HandlerKind =
  | "success"
  | "applicationFailure"
  | "bareError"
  | "privateAbortCaught"
  | "semanticFailure";

export type Handler = {
  readonly kind: HandlerKind;
  readonly reached: readonly number[];
  readonly failing?: number;
  /** A concurrent transaction that wins the commit race and changes what this one may publish. */
  readonly raceAtCommit?: "tombstone" | "aliasToOther";
};

export type Bundle = {
  readonly lineage: string;
  readonly replayId: string;
  readonly insertAlias?: { readonly alias: string; readonly finalLineage: string } | null;
  readonly ordinaryWrites: number;
  readonly schedules: number;
  readonly uploads: number;
  readonly members: readonly { readonly fullHex: string }[];
  readonly handler: Handler;
};

export type ExistingGroup = {
  readonly lineage: string;
  readonly fullHex: string;
  readonly ownerAuthenticatedAs: string;
  readonly ownerReplayId: string;
  readonly outcome: string;
};

export type Initial = {
  readonly groups: readonly ExistingGroup[];
  readonly actors: readonly {
    readonly lineage: string;
    readonly actor: string;
    readonly authenticatedAs: string;
  }[];
  readonly aliases: readonly unknown[];
  readonly tombstones: readonly string[];
};

export type Outcome =
  | "applied"
  | "applicationRefused"
  | "nonterminalBareError"
  | "nonterminalPrivateAbort"
  | "rejectedInvalidGroup"
  | "rejectedLimitExceeded"
  | "rejectedIdentityConflict"
  | "rejectedStaleEpochNonpersisted";

export type State = {
  readonly outerSettlements: number;
  readonly groups: number;
  readonly actors: number;
  readonly aliases: number;
  readonly tombstones: number;
  readonly ordinaryWrites: number;
  readonly schedules: number;
  readonly uploads: number;
  readonly insertAllocations: number;
  readonly resultPublications: number;
  readonly bodyRows: number;
};

export type TransactionResult = {
  readonly outcome: Outcome;
  readonly metrics: Metrics;
  readonly state: State;
};

const hexBytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

export type DecodedGroup = {
  readonly frameBytes: number;
  readonly groupIdHex: string;
  readonly actorHex: string;
  readonly epoch: string;
  /** The containers this group's operations address, in the canonical spelling they are counted by. */
  readonly containers: readonly string[];
};

/**
 * Decode one group far enough to meter it.
 *
 * Only two operation tags exist in this contract's strict subset, and both are decoded to
 * exhaustion rather than skipped: a group whose declared length, operation count, or trailing bytes
 * disagree with its contents is refused before it can contribute to any total. A meter computed
 * over bytes that were never validated would let a malformed group set the bundle's cost.
 */
export const decodeGroup = (fullHex: string): DecodedGroup => {
  const bytes = hexBytes(fullHex);
  const prelude = decodeGroupPrelude(bytes, bytes.length);
  if (prelude.status !== "valid") throw new Error(`CGRP/v1 ${prelude.code}`);

  const containers: string[] = [];
  let at = GROUP_PRELUDE_BYTES;
  const take = (count: number): Uint8Array => {
    if (at + count > bytes.length) throw new Error("CGRP/v1 truncated");
    const slice = bytes.subarray(at, at + count);
    at += count;
    return slice;
  };
  const hex = (slice: Uint8Array): string =>
    Array.from(slice, (byte) => byte.toString(16).padStart(2, "0")).join("");

  for (let ordinal = 0; ordinal < prelude.operationCount; ordinal += 1) {
    const tag = take(1)[0]!;
    if (tag === 0x00) {
      // A container this group creates. Its identity is the group and the ordinal that made it, so
      // two groups creating the same kind of container still address two containers.
      if (take(1)[0]! > 6) throw new Error("CGRP/v1 container kind");
      containers.push(`${prelude.groupIdHex}${ordinal.toString(16).padStart(2, "0")}`);
    } else if (tag === 0x01) {
      const address = take(1)[0]!;
      if (address === 0x00) containers.push("field");
      else if (address === 0x01) containers.push(hex(take(25)));
      else throw new Error("CGRP/v1 container address");
      if (take(1)[0]! !== 0x00) throw new Error("register value must be canonical null");
    } else {
      throw new Error("operation tag is outside this contract's strict subset");
    }
  }
  if (at !== bytes.length) throw new Error("CGRP/v1 trailing bytes");

  return {
    frameBytes: bytes.length,
    groupIdHex: prelude.groupIdHex,
    actorHex: prelude.groupIdHex.slice(0, 32),
    epoch: prelude.epoch,
    containers,
  };
};

/**
 * The bundle's aggregate cost, derived from its own bytes.
 *
 * A container is counted per field lineage and epoch, so the same container address under two
 * epochs is two containers: they are different generations of state and cost two of everything to
 * touch. The count is taken across the whole bundle rather than per member, because the limit
 * exists to bound one transaction's footprint.
 */
export const deriveMetrics = (bundle: Bundle, lineageKeyHex: string): Metrics => {
  let bodyBytes = 0;
  const containers = new Set<string>();
  for (const member of bundle.members) {
    const group = decodeGroup(member.fullHex);
    bodyBytes += group.frameBytes;
    for (const container of group.containers) {
      containers.add(`${lineageKeyHex}/${group.epoch}/${container}`);
    }
  }
  return { members: bundle.members.length, bodyBytes, distinctContainers: containers.size };
};

const zero = (initial: Initial): State => ({
  outerSettlements: 0,
  groups: initial.groups.length,
  actors: initial.actors.length,
  aliases: initial.aliases.length,
  tombstones: initial.tombstones.length,
  ordinaryWrites: 0,
  schedules: 0,
  uploads: 0,
  insertAllocations: 0,
  resultPublications: 0,
  bodyRows: 0,
});

/**
 * Execute one outer transaction.
 *
 * The order below is the contract, and each step refuses for a reason the next one could not have
 * discovered. Limits come first because they are derived from the request alone and cost nothing to
 * check; a tombstoned lineage next, because there is no field to admit against; then the handler,
 * which decides whether there is anything to admit at all; and only then the per-member identity
 * checks, which are the only ones that can leave a durable row behind.
 */
export const executeTransaction = (
  test: { readonly initial: Initial; readonly authenticatedAs: string; readonly bundle: Bundle },
  limits: Limits,
  lineageKeyHex: string,
): TransactionResult => {
  const { bundle, initial, authenticatedAs } = test;
  const metrics = deriveMetrics(bundle, lineageKeyHex);
  const state = zero(initial);
  const done = (outcome: Outcome, over: Partial<State> = {}): TransactionResult => ({
    outcome,
    metrics,
    state: { ...state, ...over },
  });

  if (
    metrics.members > limits.membersPerBundle ||
    metrics.bodyBytes > limits.bodyBytesPerBundle ||
    metrics.distinctContainers > limits.distinctContainersPerBundle
  ) {
    // Refused whole and before publication, so nothing of it is half-written — but it is still a
    // verdict, so it settles and a retry of the same oversized bundle is answered from the
    // settlement rather than metered again.
    return done("rejectedLimitExceeded", { outerSettlements: 1 });
  }

  const tombstoned =
    initial.tombstones.includes(bundle.lineage) || bundle.handler.raceAtCommit === "tombstone";
  if (tombstoned) {
    // Nonpersisted: a settlement here would be a durable row about a lineage that no longer exists,
    // and the retired lineage would grow back one attempt at a time.
    return done("rejectedStaleEpochNonpersisted", {
      tombstones: Math.max(state.tombstones, 1),
    });
  }

  if (bundle.handler.kind === "bareError") return done("nonterminalBareError");
  if (bundle.handler.kind === "privateAbortCaught") return done("nonterminalPrivateAbort");
  if (bundle.handler.kind === "applicationFailure") {
    // The application spoke before the CRDT layer did, so no group was ever decided. Its ordinary
    // writes roll back with everything else; only the outer settlement stands.
    return done("applicationRefused", { outerSettlements: 1 });
  }

  const reached = bundle.handler.reached.map((index) =>
    decodeGroup(bundle.members[index]!.fullHex),
  );
  const actors = new Set(reached.map((group) => group.actorHex));

  for (const group of reached) {
    const bound = initial.actors.find(
      (actor) => actor.lineage === bundle.lineage && actor.actor === group.actorHex,
    );
    // An actor binding is immutable. Another principal presenting the same actor is a conflicting
    // claim, not a second session of one writer, and it settles without publishing anything.
    if (bound !== undefined && bound.authenticatedAs !== authenticatedAs) {
      return done("rejectedIdentityConflict", { outerSettlements: 1 });
    }

    const existing = initial.groups.find(
      (each) =>
        each.lineage === bundle.lineage &&
        decodeGroup(each.fullHex).groupIdHex === group.groupIdHex,
    );
    if (existing !== undefined && existing.ownerReplayId !== bundle.replayId) {
      // The same group id under a different outer owner would transplant authored work from one
      // mutation's idempotency to another's.
      return done("rejectedIdentityConflict", { outerSettlements: 1 });
    }
  }

  if (bundle.handler.raceAtCommit === "aliasToOther") {
    // A concurrent transaction mapped this alias to a different row first. The speculative group
    // and actor rows roll back; the mapping that won stands.
    return done("rejectedIdentityConflict", {
      outerSettlements: 1,
      aliases: state.aliases + 1,
    });
  }

  const fresh = reached.filter(
    (group) =>
      !initial.groups.some(
        (each) =>
          each.lineage === bundle.lineage &&
          decodeGroup(each.fullHex).groupIdHex === group.groupIdHex,
      ),
  );

  if (bundle.handler.kind === "semanticFailure") {
    // The members the handler reached were authorized and identity-admitted, so the deployment has
    // an opinion about their group ids and keeps it. The ordinary work does not survive.
    return done("rejectedInvalidGroup", {
      outerSettlements: 1,
      groups: state.groups + fresh.length,
      actors: state.actors + actors.size,
    });
  }

  const alias = bundle.insertAlias ?? null;
  return done("applied", {
    outerSettlements: 1,
    groups: state.groups + fresh.length,
    actors: Math.max(state.actors, actors.size),
    aliases: state.aliases + (alias === null ? 0 : 1),
    ordinaryWrites: bundle.ordinaryWrites,
    schedules: bundle.schedules,
    uploads: bundle.uploads,
    insertAllocations: alias === null ? 0 : 1,
    resultPublications: 1,
  });
};
