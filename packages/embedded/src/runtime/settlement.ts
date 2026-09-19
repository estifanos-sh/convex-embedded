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

function cause(remote: RemoteMutationCause): EmbeddedMutationCause {
  return Object.freeze(
    remote.code === undefined
      ? { message: remote.message }
      : { code: remote.code, message: remote.message },
  );
}

export function settlement(remote: RemoteMutationSettlement): EmbeddedMutationSettlement {
  const retainedRevisions = Object.freeze(
    remote.retainedRevisions.map((revision) =>
      Object.freeze({
        id: revision.id,
        revId: revision.revId,
        table: revision.table,
      }),
    ),
  );
  const hosted = remote.hostedMs === undefined ? {} : { hostedMs: remote.hostedMs };
  switch (remote.outcome) {
    case "applied":
      return Object.freeze({
        functionName: remote.functionName,
        ...hosted,
        mutationId: remote.mutationId,
        outcome: "applied",
      });
    case "conflict":
      return Object.freeze({
        ...(remote.cause === undefined ? {} : { cause: cause(remote.cause) }),
        code: remote.code,
        functionName: remote.functionName,
        ...hosted,
        mutationId: remote.mutationId,
        outcome: "conflict",
        retainedRevisions,
      });
    case "rejected":
      return Object.freeze({
        ...(remote.cause === undefined ? {} : { cause: cause(remote.cause) }),
        code: remote.code,
        functionName: remote.functionName,
        ...hosted,
        mutationId: remote.mutationId,
        outcome: "rejected",
        retainedRevisions,
      });
    default:
      throw new Error(
        `Unexpected embedded mutation settlement: ${JSON.stringify(settlement as never)}`,
      );
  }
}
