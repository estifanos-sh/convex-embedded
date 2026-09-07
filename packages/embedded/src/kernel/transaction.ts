/**
 * Hosted admission: what one outer mutation attempt does to durable state.
 *
 * The whole design turns on one distinction. An outer *claim* is what this attempt says about a
 * member; a durable *settlement* is what the deployment has committed about it. A claim that never
 * reached identity admission — a conflicting actor binding, a retired lineage, a bundle whose owner
 * already settled different bytes — writes nothing and is reported to this caller alone. Only after
 * a member is authorized and identity-admitted can a rejection become a durable row
 * (`law:crdt-group-rejections`).
 *
 * That is why a rejected bundle is not simply "the whole thing failed". Its members land in three
 * different places: ones already durable keep what they had, newly admitted ones settle as
 * `bundleRejected`, and ones the handler never reached stay outer-only.
 */

import { identityKey, outerOwner } from "./identity.js";
import { GROUP_REJECTION_CODES, type GroupRejectionCode } from "./recovery.js";

/** The pair that decides whether two attempts carry the same authored bytes. */
export type Fingerprint = { readonly length: number; readonly digest: string };

const sameFingerprint = (left: Fingerprint, right: Fingerprint): boolean =>
  left.length === right.length && left.digest === right.digest;

export type LineageKind = "final" | "alias";
export type LineageState = "active" | "unresolved" | "removing" | "retired";

export type Lineage = {
  readonly id: string;
  readonly kind: LineageKind;
  epoch: number;
  state: LineageState;
  /** A detached field is one the application has taken out of its schema; only those may be removed. */
  detached: boolean;
  readonly originalFieldId: string;
};

export type StoredGroup = {
  readonly lineage: string;
  readonly groupId: string;
  readonly actorId: string;
  readonly epoch: number;
  readonly fingerprint: Fingerprint;
  readonly outerOwner: string;
  readonly outcome: "applied" | "rejected";
  readonly code?: GroupRejectionCode;
};

export type Settlement = {
  readonly outerOwner: string;
  readonly fingerprint: Fingerprint;
  readonly status: "applied" | "rejected";
};

export type ActorBinding = {
  readonly lineage: string;
  readonly actorId: string;
  readonly identityKey: string;
};

export type Member = {
  readonly lineage: string;
  readonly groupId: string;
  readonly actorId: string;
  readonly epoch: number;
  readonly fingerprint: Fingerprint;
  readonly dependencies: readonly { readonly lineage: string; readonly groupId: string }[];
};

export type Insert = {
  readonly lineage: string;
  readonly insertOrdinal: number;
  readonly table: string;
  readonly field: string;
  readonly finalKey: string;
};

export type Handler =
  | { readonly kind: "success"; readonly reached: readonly { readonly groupId: string }[] }
  | { readonly kind: "semanticFailure"; readonly reached: readonly { readonly groupId: string }[] }
  | {
      readonly kind: "missingDependencyCaught";
      readonly reached: readonly { readonly groupId: string }[];
    }
  | { readonly kind: "bareError"; readonly reached: readonly { readonly groupId: string }[] };

export type Bundle = {
  readonly id: string;
  readonly mutationId: string;
  readonly replayId: string;
  readonly fingerprint: Fingerprint;
  readonly ordinaryEffects: number;
  readonly inserts: readonly Insert[];
  readonly members: readonly Member[];
  readonly handler: Handler;
};

export type MemberOutcome = {
  readonly lineage: string;
  readonly groupId: string;
  readonly outcome: "applied" | "rejected";
  readonly code?: GroupRejectionCode;
  /** Where this outcome lives: a durable group row, or a claim reported only to this attempt. */
  readonly source: "createdGroup" | "existingGroup" | "outerClaim";
};

export type AttemptResult =
  | {
      readonly status: "applied";
      readonly order: readonly { lineage: string; groupId: string }[];
      /**
       * What each member settled as, including members this attempt merely reproduced. An exact
       * existing group is a no-op whose stored disposition the deployment still owes the caller —
       * a retry must learn that its group was rejected, not that the attempt as a whole applied.
       */
      readonly members: readonly MemberOutcome[];
    }
  | { readonly status: "duplicate"; readonly settlement: "applied" | "rejected" }
  | { readonly status: "nonterminal"; readonly cause: "missingDependency" | "bareError" }
  | {
      readonly status: "rejected";
      /** `outer` never persists; `bundle` persists the members it admitted; `nonpersisted` writes nothing. */
      readonly scope: "outer" | "bundle" | "nonpersisted";
      readonly code: GroupRejectionCode;
      readonly members: readonly MemberOutcome[];
    };

export type Counts = {
  readonly settlements: number;
  readonly groups: number;
  readonly actors: number;
  readonly mappings: number;
  readonly tombstones: number;
  readonly activeLineages: number;
  readonly removingLineages: number;
  readonly ordinaryEffects: number;
};

const isRejection = (code: string): code is GroupRejectionCode =>
  (GROUP_REJECTION_CODES as readonly string[]).includes(code);

/**
 * The deployment's durable state, and the one operation that changes it.
 *
 * Every mutation here is applied to a copy first and published only if the attempt commits, because
 * a private abort must leave nothing behind — not a group, not an actor binding, not an ordinary
 * effect. Rolling back by undoing each write in turn would need every write to have an inverse, and
 * the alias mapping does not have one.
 */
export class Deployment {
  private lineages: Lineage[];
  private groups: StoredGroup[] = [];
  private settlements: Settlement[] = [];
  private actors: ActorBinding[] = [];
  private mappings: { lineage: string; finalKey: string }[] = [];
  private tombstones: { lineage: string; originalFieldId: string }[] = [];
  private ordinaryEffects = 0;
  /** What a removal page still has to delete, in the order the pages walk it. */
  private removalQueue = new Map<string, string[]>();

  constructor(initial: {
    readonly lineages: readonly Lineage[];
    readonly groups?: readonly StoredGroup[];
    readonly settlements?: readonly Settlement[];
    readonly actors?: readonly ActorBinding[];
    readonly mappings?: readonly { lineage: string; finalKey: string }[];
    readonly ordinaryEffects?: number;
  }) {
    this.lineages = initial.lineages.map((lineage) => ({ ...lineage }));
    this.groups = [...(initial.groups ?? [])];
    this.settlements = [...(initial.settlements ?? [])];
    this.actors = [...(initial.actors ?? [])];
    this.mappings = [...(initial.mappings ?? [])].map((each) => ({ ...each }));
    this.ordinaryEffects = initial.ordinaryEffects ?? 0;
  }

  counts(): Counts {
    return {
      settlements: this.settlements.length,
      groups: this.groups.length,
      actors: this.actors.length,
      mappings: this.mappings.length,
      tombstones: this.tombstones.length,
      activeLineages: this.lineages.filter(
        (lineage) => lineage.state === "active" || lineage.state === "unresolved",
      ).length,
      removingLineages: this.lineages.filter((lineage) => lineage.state === "removing").length,
      ordinaryEffects: this.ordinaryEffects,
    };
  }

  private lineage(id: string): Lineage | undefined {
    return this.lineages.find((each) => each.id === id);
  }

  /**
   * Run one outer attempt.
   *
   * The order is contract. The owner's existing settlement is classified before the handler runs,
   * so an exact retry costs no execution and cannot double an ordinary effect. Then the handler
   * decides whether there is anything to admit at all: a private abort leaves no trace, which is
   * what lets a client retry it safely.
   */
  async attempt(tokenIdentifier: string, bundle: Bundle): Promise<AttemptResult> {
    const identity = await identityKey(tokenIdentifier);
    const owner = await outerOwner(rawIdentity(identity), bundle.replayId);

    const settled = this.settlements.find((each) => each.outerOwner === owner);
    if (settled !== undefined) {
      // An exact retry reproduces its settlement without re-executing anything; a different
      // fingerprint under the same owner is a replay conflict before the handler is entered.
      if (sameFingerprint(settled.fingerprint, bundle.fingerprint)) {
        return { status: "duplicate", settlement: settled.status };
      }
      this.publish({ groups: [], actors: [], mappings: [] }, bundle, owner, "rejected");
      return {
        status: "rejected",
        scope: "outer",
        code: "identityConflict",
        members: bundle.members.map((member) => claim(member, "identityConflict")),
      };
    }

    const reached = new Set(bundle.handler.reached.map((each) => each.groupId));
    const reachedMembers = bundle.members.filter((member) => reached.has(member.groupId));

    if (bundle.handler.kind === "missingDependencyCaught" || bundle.handler.kind === "bareError") {
      // A private abort publishes nothing: no settlement, no group, no actor, no ordinary effect.
      return {
        status: "nonterminal",
        cause: bundle.handler.kind === "bareError" ? "bareError" : "missingDependency",
      };
    }

    const outcomes: MemberOutcome[] = [];
    const staged: {
      groups: StoredGroup[];
      actors: ActorBinding[];
      mappings: { lineage: string; finalKey: string }[];
    } = { groups: [], actors: [], mappings: [] };

    for (const member of reachedMembers) {
      const lineage = this.lineage(member.lineage);

      // A retired lineage refuses before anything else is read, and persists nothing. The cached
      // settlement above is the one thing that outranks it — that answer was already given — but
      // once it is acknowledged away, current authorization runs and there is no field to settle
      // against. A durable row here would let a tombstoned lineage grow back one attempt at a time.
      if (lineage === undefined || lineage.state === "retired" || lineage.state === "removing") {
        return {
          status: "rejected",
          scope: "nonpersisted",
          code: "staleEpoch",
          members: bundle.members.map((each) =>
            each.groupId === member.groupId
              ? claim(each, "staleEpoch")
              : claim(each, "bundleRejected"),
          ),
        };
      }

      const existing = this.groups.find(
        (each) => each.lineage === member.lineage && each.groupId === member.groupId,
      );

      // Identity before epoch: an exact settled group reproduces whatever it settled as, even from
      // a generation that has since been superseded.
      if (existing !== undefined) {
        if (!sameFingerprint(existing.fingerprint, member.fingerprint)) {
          this.publish({ groups: [], actors: [], mappings: [] }, bundle, owner, "rejected");
          return outerConflict(bundle, member);
        }
        const bound = this.actors.find(
          (each) => each.lineage === member.lineage && each.actorId === member.actorId,
        );
        // An actor binding is immutable. Another principal presenting the same actor is a
        // conflicting claim, not a second session of the same writer.
        if (bound !== undefined && bound.identityKey !== identity) {
          this.publish({ groups: [], actors: [], mappings: [] }, bundle, owner, "rejected");
          return outerConflict(bundle, member);
        }
        outcomes.push({
          lineage: member.lineage,
          groupId: member.groupId,
          outcome: existing.outcome,
          ...(existing.code === undefined ? {} : { code: existing.code }),
          source: "existingGroup",
        });
        continue;
      }

      const bound = this.actors.find(
        (each) => each.lineage === member.lineage && each.actorId === member.actorId,
      );
      if (bound !== undefined && bound.identityKey !== identity) {
        this.publish({ groups: [], actors: [], mappings: [] }, bundle, owner, "rejected");
        return outerConflict(bundle, member);
      }

      const alreadyStaged = staged.actors.some(
        (each) => each.lineage === member.lineage && each.actorId === member.actorId,
      );
      if (bound === undefined && !alreadyStaged) {
        staged.actors.push({
          lineage: member.lineage,
          actorId: member.actorId,
          identityKey: identity,
        });
      }

      if (member.epoch !== lineage.epoch) {
        // Authorized and identity-admitted, so this one is durable: the deployment has an opinion
        // about this group id and must keep it, or a replay would be admitted a second time.
        staged.groups.push({
          lineage: member.lineage,
          groupId: member.groupId,
          actorId: member.actorId,
          epoch: member.epoch,
          fingerprint: member.fingerprint,
          outerOwner: owner,
          outcome: "rejected",
          code: "staleEpoch",
        });
        outcomes.push({
          lineage: member.lineage,
          groupId: member.groupId,
          outcome: "rejected",
          code: "staleEpoch",
          source: "createdGroup",
        });
        this.publish(staged, bundle, owner, "rejected");
        return { status: "rejected", scope: "bundle", code: "staleEpoch", members: outcomes };
      }

      staged.groups.push({
        lineage: member.lineage,
        groupId: member.groupId,
        actorId: member.actorId,
        epoch: member.epoch,
        fingerprint: member.fingerprint,
        outerOwner: owner,
        outcome: "applied",
      });
      outcomes.push({
        lineage: member.lineage,
        groupId: member.groupId,
        outcome: "applied",
        source: "createdGroup",
      });
    }

    for (const insert of bundle.inserts) {
      const lineage = this.lineage(insert.lineage);
      if (lineage === undefined) continue;
      const mapped = this.mappings.find((each) => each.lineage === insert.lineage);
      if (mapped !== undefined && mapped.finalKey !== insert.finalKey) {
        this.publish({ groups: [], actors: [], mappings: [] }, bundle, owner, "rejected");
        // An alias maps to one row, once and forever. A second attempt naming a different row is a
        // different lineage wearing the same alias, and admitting it would silently move authored
        // history from one document to another.
        return {
          status: "rejected",
          scope: "outer",
          code: "identityConflict",
          members: bundle.members.map((each) => claim(each, "identityConflict")),
        };
      }
      if (mapped === undefined)
        staged.mappings.push({ lineage: insert.lineage, finalKey: insert.finalKey });
    }

    if (bundle.handler.kind === "semanticFailure") {
      // The handler stopped *at* its last reached member, so that one carries the semantic code.
      // Members admitted before it settle durably as `bundleRejected` — they were authorized and
      // identity-admitted, so the deployment has an opinion about their group ids and must keep it.
      // Members the handler never reached settle nothing and remain claims.
      const members: MemberOutcome[] = outcomes.map((each, index) => ({
        ...each,
        outcome: "rejected" as const,
        code:
          index === outcomes.length - 1 ? ("invalidGroup" as const) : ("bundleRejected" as const),
      }));
      for (const member of bundle.members) {
        if (!reached.has(member.groupId)) members.push(claim(member, "bundleRejected"));
      }
      this.publish(
        {
          ...staged,
          groups: staged.groups.map((group, index) => ({
            ...group,
            outcome: "rejected" as const,
            code:
              index === staged.groups.length - 1
                ? ("invalidGroup" as const)
                : ("bundleRejected" as const),
          })),
        },
        bundle,
        owner,
        "rejected",
      );
      return { status: "rejected", scope: "bundle", code: "invalidGroup", members };
    }

    this.publish(staged, bundle, owner, "applied");
    return {
      status: "applied",
      order: outcomes.map((each) => ({ lineage: each.lineage, groupId: each.groupId })),
      members: outcomes,
    };
  }

  private publish(
    staged: {
      groups: StoredGroup[];
      actors: ActorBinding[];
      mappings: { lineage: string; finalKey: string }[];
    },
    bundle: Bundle,
    owner: string,
    status: "applied" | "rejected",
  ): void {
    this.groups.push(...staged.groups);
    this.actors.push(...staged.actors);
    this.mappings.push(...staged.mappings);
    for (const mapping of staged.mappings) {
      const lineage = this.lineage(mapping.lineage);
      if (lineage !== undefined && lineage.state === "unresolved") lineage.state = "active";
    }
    this.settlements.push({ outerOwner: owner, fingerprint: bundle.fingerprint, status });
    // Only an applied attempt keeps its ordinary writes. Every rejection — outer or admitted —
    // rolls the handler's ordinary work back while the settlement it earned stays, which is what
    // makes the rejection reproducible without re-running the effects that produced it.
    if (status === "applied") this.ordinaryEffects += bundle.ordinaryEffects;
  }

  /**
   * Remove one settlement, which is what makes the client's replay envelope safe to drop.
   *
   * The fingerprint is compared rather than trusted, and a mismatch deletes nothing: the client is
   * acknowledging bytes the deployment does not hold, so the settlement it does hold is still
   * owed to somebody.
   */
  async acknowledge(
    tokenIdentifier: string,
    replayId: string,
    fingerprint: Fingerprint,
  ): Promise<{ readonly deleted: boolean }> {
    const identity = await identityKey(tokenIdentifier);
    const owner = await outerOwner(rawIdentity(identity), replayId);
    const index = this.settlements.findIndex(
      (each) => each.outerOwner === owner && sameFingerprint(each.fingerprint, fingerprint),
    );
    if (index < 0) return { deleted: false };
    this.settlements.splice(index, 1);
    return { deleted: true };
  }

  /**
   * Begin removing a detached lineage.
   *
   * The tombstone is installed in the same step that starts removal, not at the end: between the
   * two an attempt could otherwise re-admit the very lineage being removed, and it would grow back
   * one page at a time.
   */
  startRemoval(
    lineageId: string,
    expectedEpoch: number,
    originalFieldId: string,
  ): { readonly status: "started" | "alreadyRemoving" } {
    const lineage = this.lineage(lineageId);
    if (lineage === undefined) throw new Error(`unknown lineage ${lineageId}`);
    if (lineage.state === "removing" || lineage.state === "retired") {
      return { status: "alreadyRemoving" };
    }
    if (!lineage.detached) throw new Error("an attached field cannot be removed");
    if (lineage.epoch !== expectedEpoch) throw new Error("expectedEpoch does not match");
    lineage.state = "removing";
    this.tombstones.push({ lineage: lineageId, originalFieldId });
    // This lineage's own canonical rows, in a fixed order so a crash between pages resumes where it
    // stopped, and the field row last: while it stands, an attempt can still find the lineage to
    // refuse against. A settlement is owned by a principal and a replay rather than by a lineage,
    // so it is not this removal's to delete.
    this.removalQueue.set(lineageId, [
      ...this.groups.filter((each) => each.lineage === lineageId).map(() => "group"),
      ...this.actors.filter((each) => each.lineage === lineageId).map(() => "actor"),
      ...this.mappings.filter((each) => each.lineage === lineageId).map(() => "mapping"),
      "field",
    ]);
    return { status: "started" };
  }

  /** One bounded page of removal. The tombstone outlives all of it. */
  removePage(
    lineageId: string,
    limit: number,
  ): { readonly deleted: number; readonly done: boolean } {
    const queue = this.removalQueue.get(lineageId) ?? [];
    let deleted = 0;
    while (deleted < limit && queue.length > 0) {
      const next = queue.shift()!;
      if (next === "field") {
        // The lineage row itself. Its tombstone stays behind forever: the alias must never be
        // reassignable, or a replay carrying an old provisional id would recreate what was removed.
        const lineage = this.lineage(lineageId);
        if (lineage !== undefined) lineage.state = "retired";
      } else if (next === "group") {
        const at = this.groups.findIndex((each) => each.lineage === lineageId);
        if (at >= 0) this.groups.splice(at, 1);
      } else if (next === "actor") {
        const at = this.actors.findIndex((each) => each.lineage === lineageId);
        if (at >= 0) this.actors.splice(at, 1);
      } else {
        const at = this.mappings.findIndex((each) => each.lineage === lineageId);
        if (at >= 0) this.mappings.splice(at, 1);
      }
      deleted += 1;
    }
    const done = queue.length === 0;
    if (done) this.removalQueue.delete(lineageId);
    return { deleted, done };
  }
}

const rawIdentity = (key: string): Uint8Array =>
  Uint8Array.from(key.slice(4).match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const claim = (member: Member, code: string): MemberOutcome => ({
  lineage: member.lineage,
  groupId: member.groupId,
  outcome: "rejected",
  ...(isRejection(code) ? { code } : {}),
  source: "outerClaim",
});

/**
 * An outer conflict refuses the whole bundle and persists none of it.
 *
 * The conflicting member carries the conflict; every other member carries `bundleRejected`. Both
 * are claims: nothing about this attempt reached identity admission, so the deployment's state is
 * exactly what it was.
 */
const outerConflict = (bundle: Bundle, conflicting: Member): AttemptResult => ({
  status: "rejected",
  scope: "outer",
  code: "identityConflict",
  members: bundle.members.map((member) =>
    member.groupId === conflicting.groupId
      ? claim(member, "identityConflict")
      : claim(member, "bundleRejected"),
  ),
});
