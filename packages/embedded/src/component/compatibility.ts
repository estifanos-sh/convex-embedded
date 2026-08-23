export type PriorMutationIdentity = {
  fingerprint: string;
  logicalFingerprint: string;
  replayId: string;
  outcome: "applied" | "conflict" | "rejected" | "rebase";
};

export type CurrentMutationIdentity = {
  fingerprint: string;
  logicalFingerprint: string;
  mutationId: string;
  replayId: string;
};

type ReplayCrdtIdentity = {
  effectId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "loro" | "set";
  hash: string;
};

type SettledCrdtIdentity = {
  effectId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "loro" | "set";
  hash: string;
  cursor: string;
};

/** Whether a current attempt is the same logical mutation as an older settlement. */
export function mutationIdentityMatches(
  prior: PriorMutationIdentity,
  current: CurrentMutationIdentity,
): boolean {
  return prior.logicalFingerprint === current.logicalFingerprint;
}

/** Whether an exact replay attempt may reuse an older settlement. */
export function mutationReplayMatches(
  prior: PriorMutationIdentity,
  current: CurrentMutationIdentity,
): boolean {
  if (prior.logicalFingerprint !== current.logicalFingerprint) return false;
  return prior.fingerprint === current.fingerprint || prior.outcome === "applied";
}

/** Rebind a cached applied acknowledgement to the current prepared row identities. */
export function mutationReplaySettlement<Settlement extends { outcome: string; crdt: unknown[] }>(
  settlement: Settlement,
  current: readonly unknown[],
): Settlement {
  const acknowledgements = settlement.crdt as SettledCrdtIdentity[];
  const effects = current as ReplayCrdtIdentity[];
  const sameEffect = (acknowledgement: SettledCrdtIdentity, effect: ReplayCrdtIdentity) => {
    if (
      typeof effect.effectId === "string" &&
      typeof effect.hash === "string" &&
      typeof acknowledgement.effectId === "string" &&
      typeof acknowledgement.hash === "string"
    ) {
      return acknowledgement.effectId === effect.effectId && acknowledgement.hash === effect.hash;
    }
    return false;
  };
  if (
    settlement.outcome !== "applied" ||
    acknowledgements.length !== effects.length ||
    !acknowledgements.every((acknowledgement, index) => {
      const effect = effects[index];
      return (
        effect !== undefined &&
        acknowledgement.table === effect.table &&
        acknowledgement.field === effect.field &&
        acknowledgement.kind === effect.kind &&
        sameEffect(acknowledgement, effect)
      );
    })
  ) {
    return settlement;
  }
  return {
    ...settlement,
    crdt: acknowledgements.map((acknowledgement, index) => ({
      ...acknowledgement,
      rowId: effects[index]!.rowId,
    })),
  } as Settlement;
}
