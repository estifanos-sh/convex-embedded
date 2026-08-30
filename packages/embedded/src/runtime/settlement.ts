/** The application-facing shape of one terminal durable mutation settlement. */
import type { RemoteMutationCause, RemoteMutationSettlement } from "../storage/types";

/** A revision retained while applying an authoritative mutation settlement. @public */
export interface EmbeddedRetainedRevision {
  readonly id: string;
  readonly revId: string;
  readonly table: string;
}

/**
 * Why one replicated mutation was refused, when the closed code alone cannot say.
 *
 * @remarks
 * Reported, never persisted: `code` is the Convex application error code the hosted failure
 * carried when it had one, and `message` is that failure's text bounded to 512 characters.
 *
 * @public
 */
export interface EmbeddedMutationCause {
  readonly code?: string;
  readonly message: string;
}

/**
 * A terminal durable settlement for one replicated mutation.
 *
 * @remarks
 * This is a live-only channel: subscribing never replays prior settlements.
 * A rebase is an internal retry step and is intentionally absent from this union.
 *
 * @public
 */
export type EmbeddedMutationSettlement =
  | {
      readonly outcome: "applied";
      readonly mutationId: string;
      readonly functionName: string;
    }
  | {
      readonly outcome: "conflict";
      readonly code: "EMBEDDED_CONFLICT";
      readonly mutationId: string;
      readonly functionName: string;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    }
  | {
      readonly outcome: "rejected";
      readonly code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
      /** Present when the rejection came from a thrown hosted error rather than a settlement. */
      readonly cause?: EmbeddedMutationCause;
      readonly mutationId: string;
      readonly functionName: string;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    };

/**
 * The message is bounded where the cause is produced, by `CAUSE_MESSAGE_MAX` in the remote driver,
 * so this boundary republishes it rather than truncating an already-truncated value a second time.
 */
function toEmbeddedMutationCause(cause: RemoteMutationCause): EmbeddedMutationCause {
  return Object.freeze(
    cause.code === undefined
      ? { message: cause.message }
      : { code: cause.code, message: cause.message },
  );
}

export function toEmbeddedMutationSettlement(
  settlement: RemoteMutationSettlement,
): EmbeddedMutationSettlement {
  const retainedRevisions = Object.freeze(
    settlement.retainedRevisions.map((revision) =>
      Object.freeze({
        id: revision.id,
        revId: revision.revId,
        table: revision.table,
      }),
    ),
  );
  switch (settlement.outcome) {
    case "applied":
      return Object.freeze({
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "applied",
      });
    case "conflict":
      return Object.freeze({
        code: settlement.code,
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "conflict",
        retainedRevisions,
      });
    case "rejected":
      return Object.freeze({
        ...(settlement.cause === undefined
          ? {}
          : { cause: toEmbeddedMutationCause(settlement.cause) }),
        code: settlement.code,
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "rejected",
        retainedRevisions,
      });
    default:
      throw new Error(
        `Unexpected embedded mutation settlement: ${JSON.stringify(settlement as never)}`,
      );
  }
}
