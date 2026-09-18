import type { RemoteMutationCause, RemoteMutationSettlement } from "../storage/types";

/** A revision retained locally after a conflicting or rejected hosted mutation. */
export interface EmbeddedRetainedRevision {
  readonly id: string;
  readonly revId: string;
  readonly table: string;
}

/** Application-provided reason attached to a rejected mutation. */
export interface EmbeddedMutationCause {
  readonly code?: string;
  readonly message: string;
}

/** The authoritative outcome reported after a locally committed hosted mutation settles. */
export type EmbeddedMutationSettlement =
  | {
      readonly outcome: "applied";
      readonly mutationId: string;
      readonly functionName: string;
      /** Milliseconds between dispatching the push and observing its verdict. */
      readonly hostedMs?: number;
    }
  | {
      readonly outcome: "conflict";
      readonly code: "EMBEDDED_CONFLICT";
      /** Which read the deployment could not honour, and what it held instead. */
      readonly cause?: EmbeddedMutationCause;
      readonly mutationId: string;
      readonly functionName: string;
      readonly hostedMs?: number;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    }
  | {
      readonly outcome: "rejected";
      readonly code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
      readonly cause?: EmbeddedMutationCause;
      readonly mutationId: string;
      readonly functionName: string;
      readonly hostedMs?: number;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    };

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
  const hosted = settlement.hostedMs === undefined ? {} : { hostedMs: settlement.hostedMs };
  switch (settlement.outcome) {
    case "applied":
      return Object.freeze({
        functionName: settlement.functionName,
        ...hosted,
        mutationId: settlement.mutationId,
        outcome: "applied",
      });
    case "conflict":
      return Object.freeze({
        ...(settlement.cause === undefined
          ? {}
          : { cause: toEmbeddedMutationCause(settlement.cause) }),
        code: settlement.code,
        functionName: settlement.functionName,
        ...hosted,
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
        ...hosted,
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
