/**
 * Device-local recovery: what a binding keeps when a write does not land.
 *
 * A rejected write is not a verdict on what it carried. A stopped worker, a dropped connection, and
 * a failed local commit all reject writes the store would have accepted, so the binding's default
 * is to keep the authored groups under the identities they were authored with and offer them again.
 * Re-authoring them instead would mint new `(actor, counter)` identities for operations that may
 * already be durable somewhere, which is the one divergence a CRDT cannot heal.
 *
 * Exactly two things are a verdict (`law:crdt-binding-recovery`): a terminal group disposition the
 * host settled, and an application's own refusal. Everything else — including every
 * `EMBEDDED_ERROR_CODES` value, each of which names an infrastructure disposition — is evidence for
 * the transient case rather than against it. An unclassifiable failure keeps the work.
 *
 * The four status facts are orthogonal and none stands in for another: `lifecycle` is the handle,
 * `dirty` is whether any work is unsettled, `error` is the first current transient failure, and
 * `refused` counts terminal refusals. Error and refusal coexist; closing changes only lifecycle.
 */

const encoder = new TextEncoder();

/**
 * The closed terminal dispositions a host settles a group under (`law:crdt-group-rejections`).
 * These are group codes, deliberately not `EMBEDDED_ERROR_CODES` values: one names what happened to
 * an authored group and the other names what happened to the transport.
 */
export const GROUP_REJECTION_CODES = [
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
] as const;
export type GroupRejectionCode = (typeof GROUP_REJECTION_CODES)[number];

const isGroupRejection = (code: string | undefined): code is GroupRejectionCode =>
  code !== undefined && (GROUP_REJECTION_CODES as readonly string[]).includes(code);

/** A bounded reason a disposition was reached: the originating code, if any, and its text. */
export type Cause = { readonly code?: string; readonly message: string };

export type Verdict =
  | { readonly kind: "terminal"; readonly code: GroupRejectionCode; readonly cause: Cause }
  | { readonly kind: "transient"; readonly cause: Cause };

/**
 * Classify one failure.
 *
 * `applicationRefused` is the caller's report that the failure arrived as the application's own
 * answer rather than as a transport fault — the `ConvexError` case. It is passed in rather than
 * sniffed from the message, because a message is untrusted text and inferring a verdict from it
 * would let an application's own wording destroy authored work.
 */
export const classify = (
  cause: Cause,
  options: { readonly applicationRefused?: boolean } = {},
): Verdict => {
  if (isGroupRejection(cause.code)) return { kind: "terminal", code: cause.code, cause };
  if (options.applicationRefused === true) return { kind: "terminal", code: "invalidGroup", cause };
  return { kind: "transient", cause };
};

export type AuthoredGroup = {
  readonly id: string;
  /** The groups this one was authored on top of; a refusal blocks them all until it is removed. */
  readonly dependencies: readonly string[];
};

export type Refusal = {
  readonly id: string;
  readonly code: GroupRejectionCode;
  readonly cause: Cause;
};

const compareIdsDescending = (left: string, right: string): number => {
  const a = encoder.encode(left);
  const b = encoder.encode(right);
  const shared = Math.min(a.length, b.length);
  for (let index = 0; index < shared; index += 1) {
    if (a[index] !== b[index]) return b[index]! - a[index]!;
  }
  return b.length - a.length;
};

/**
 * The order refusals must be removed in, which is therefore the order they are listed in.
 *
 * A refusal cannot be removed while something still depends on it, so the list puts every
 * descendant ahead of what it depends on. That makes the removal order discoverable from the list
 * itself rather than requiring a second method to ask for it.
 *
 * Between refusals that depend on nothing in common the order would otherwise be arbitrary, so it
 * is fixed by descending canonical group-id bytes. Arbitrary here would mean a list that reorders
 * between two calls that saw the same state, and a caller walking it would remove things twice or
 * miss them.
 *
 * The greedy step is what produces both: repeatedly take the greatest id among those with no
 * remaining unlisted dependent. Interleaving between independent chains falls out of it rather than
 * being a separate rule — a chain whose head sorts high does not get to finish before a competing
 * chain's own eligible member is considered.
 */
export const refusalOrder = (
  refusals: readonly Refusal[],
  groups: ReadonlyMap<string, AuthoredGroup>,
): readonly Refusal[] => {
  const remaining = new Map(refusals.map((refusal) => [refusal.id, refusal]));
  /** For each refusal, the refusals that depend on it and have not been listed yet. */
  const dependents = new Map<string, Set<string>>();
  for (const id of remaining.keys()) dependents.set(id, new Set());
  for (const id of remaining.keys()) {
    for (const dependency of groups.get(id)?.dependencies ?? []) {
      dependents.get(dependency)?.add(id);
    }
  }

  const ordered: Refusal[] = [];
  while (remaining.size > 0) {
    const eligible = [...remaining.keys()].filter((id) => dependents.get(id)!.size === 0);
    if (eligible.length === 0) {
      // Authored dependencies are acyclic by construction, so this is a corrupt recovery view
      // rather than a case to order past.
      throw new Error("refusal dependencies are cyclic");
    }
    const next = eligible.sort(compareIdsDescending)[0]!;
    ordered.push(remaining.get(next)!);
    remaining.delete(next);
    for (const set of dependents.values()) set.delete(next);
  }
  return ordered;
};

export type RemovalRejection = "dependentsRemain" | "unknownRefusal";

export class RecoveryError extends Error {
  constructor(
    readonly rejection: RemovalRejection,
    detail?: string,
  ) {
    super(detail === undefined ? rejection : `${rejection}: ${detail}`);
    this.name = "RecoveryError";
  }
}

/**
 * Removing one refusal, which is the only thing that unblocks authoring that depended on it.
 *
 * The list is advisory and this is not: a caller may have read the order and then acted on a state
 * that has since changed, so the dependents are revalidated here rather than trusted from the list.
 */
export const requireRemovable = (
  id: string,
  refusals: readonly Refusal[],
  groups: ReadonlyMap<string, AuthoredGroup>,
): void => {
  if (!refusals.some((refusal) => refusal.id === id)) {
    throw new RecoveryError("unknownRefusal", id);
  }
  const blocking = refusals.filter(
    (refusal) => refusal.id !== id && (groups.get(refusal.id)?.dependencies ?? []).includes(id),
  );
  if (blocking.length > 0) {
    throw new RecoveryError("dependentsRemain", blocking.map((refusal) => refusal.id).join(", "));
  }
};

export type BindingStatus = {
  readonly lifecycle: "open" | "closed";
  readonly dirty: boolean;
  readonly error: Cause | null;
  readonly refused: number;
};

/**
 * The four facts, derived rather than stored, so they cannot drift apart.
 *
 * Closing is the one transition that touches only `lifecycle`. A closed handle that still holds
 * refused work reports it: dropping the count on close would let an application close a handle and
 * conclude the work it refused had gone somewhere.
 */
export const status = (state: {
  readonly closed: boolean;
  readonly pending: readonly AuthoredGroup[];
  readonly error: Cause | null;
  readonly refusals: readonly Refusal[];
}): BindingStatus => ({
  lifecycle: state.closed ? "closed" : "open",
  dirty: state.pending.length > 0,
  error: state.error,
  refused: state.refusals.length,
});
