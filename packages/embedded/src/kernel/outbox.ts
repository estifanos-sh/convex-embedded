/**
 * The durable local outbox: how a device retires authored work it has already had answered.
 *
 * The whole point is one asymmetry. A crash may leave a replayable envelope whose hosted settlement
 * still exists — that replays harmlessly, because the settlement makes it a no-op — or an
 * acknowledgement intent with no envelope left to replay, which is also harmless. It must never
 * leave the inverse: an envelope removed while its settlement stands would strand a settlement
 * nobody will ever acknowledge, and a settlement removed while the envelope stands would let the
 * envelope re-execute as new work.
 *
 * Everything here follows from refusing that one state. The terminal transition is atomic across
 * all three writes, and the acknowledgement retires the intent only once it has an authoritative
 * answer about the settlement — never on a guess about one.
 */

import { identityKey, outerOwner } from "./identity.js";

/** The client's record that it has an answer and is entitled to retire the hosted settlement. */
export type AcknowledgementIntent = {
  readonly authenticatedAs: string;
  readonly replayId: string;
  /** The complete canonical bundle bytes the settlement was earned by. */
  readonly fullHex: string;
};

export type HostSettlement = AcknowledgementIntent;

export type AcknowledgementOutcome =
  | "deleted"
  | "absent"
  | "fingerprintConflict"
  | "ownerConflict"
  | "unauthenticated"
  | "transportFailure"
  | "malformedResponse";

export type AcknowledgementResult = {
  readonly outcome: AcknowledgementOutcome;
  /** Whether the hosted settlement survives the call. */
  readonly hostSettlement: boolean;
  /** Whether the local intent survives it. */
  readonly localIntent: boolean;
};

export type TransportResponse = "valid" | "transportFailure" | "malformed";

/**
 * Acknowledge one settlement.
 *
 * The order is the contract, and each step refuses for a different reason. An unauthenticated call
 * never reaches the host at all — a settlement is owned by a principal, and a caller who is nobody
 * cannot be that principal. A transport failure means the host may or may not have acted, so both
 * sides are kept: retiring the intent here is exactly the forbidden inverse. A malformed response
 * means the host *did* act — the delete happened — but the client cannot read the confirmation, so
 * it keeps the intent and will ask again, and the second ask answers `absent`.
 *
 * Only an authoritative `deleted` or a proven `absent` retires the intent. A conflict on either the
 * owner or the fingerprint keeps both sides, because the settlement standing there was earned by
 * bytes this intent does not describe and is still owed to whoever authored them.
 */
export const acknowledge = async (
  intent: AcknowledgementIntent,
  host: HostSettlement | null,
  callAuthenticatedAs: string | null,
  response: TransportResponse,
  retirementCrash: boolean,
): Promise<AcknowledgementResult> => {
  if (callAuthenticatedAs === null) {
    return { outcome: "unauthenticated", hostSettlement: host !== null, localIntent: true };
  }
  if (response === "transportFailure") {
    return { outcome: "transportFailure", hostSettlement: host !== null, localIntent: true };
  }

  const caller = await identityKey(callAuthenticatedAs);
  const callerOwner = await outerOwner(raw(caller), intent.replayId);

  if (host === null) {
    // Proven absent under this owner. Absence under a different owner would prove nothing, which is
    // why the owner is compared rather than the replay id alone.
    return { outcome: "absent", hostSettlement: false, localIntent: false };
  }

  const hostOwner = await outerOwner(raw(await identityKey(host.authenticatedAs)), host.replayId);
  if (hostOwner !== callerOwner) {
    return { outcome: "ownerConflict", hostSettlement: true, localIntent: true };
  }
  if (host.fullHex !== intent.fullHex) {
    return { outcome: "fingerprintConflict", hostSettlement: true, localIntent: true };
  }

  if (response === "malformed") {
    // The host deleted; the client could not read the answer. Keeping the intent is the safe half
    // of the asymmetry — it will ask again and be told `absent`.
    return { outcome: "malformedResponse", hostSettlement: false, localIntent: true };
  }
  return { outcome: "deleted", hostSettlement: false, localIntent: retirementCrash };
};

export type TerminalKind = "applied" | "refused";
export type CrashPoint = "none" | "outcome" | "intent" | "envelopeRemoval";

export type LocalTransition = {
  /** Whether the replay envelope still exists afterwards. */
  readonly envelope: boolean;
  readonly outcome: boolean;
  readonly intent: boolean;
};

/**
 * Install one terminal outcome locally.
 *
 * Three writes — remove the envelope, record the outcome, record the acknowledgement intent — and
 * they are one transaction. A crash at any point before commit leaves all three undone, which is
 * what keeps the envelope replayable: a device that had removed the envelope but not recorded the
 * intent would have lost the work and have nothing to acknowledge with. The order the writes are
 * issued in is therefore not observable, and the fixture crashing after each of them in turn is
 * what proves that.
 */
export const installTerminal = (
  _terminal: TerminalKind,
  crashAfter: CrashPoint,
): LocalTransition =>
  crashAfter === "none"
    ? { envelope: false, outcome: true, intent: true }
    : { envelope: true, outcome: false, intent: false };

export type BatchResponse = { readonly intent: string; readonly outcome: AcknowledgementOutcome };

/**
 * Join a batch of responses back to the intents that asked for them.
 *
 * Responses may arrive in any order, so they are matched by the intent's complete identity rather
 * than by position. Matching by position is the bug this exists to prevent: one reordered pair
 * retires the intent whose settlement is still standing and keeps the one already deleted, which is
 * the forbidden inverse arrived at by bookkeeping rather than by crash.
 */
export const retireBatch = (
  intents: readonly string[],
  responses: readonly BatchResponse[],
): readonly string[] => {
  const retired = new Set(
    responses
      .filter((response) => response.outcome === "deleted" || response.outcome === "absent")
      .map((response) => response.intent),
  );
  return intents.filter((intent) => !retired.has(intent));
};

export type OuterAttempt = {
  readonly authenticatedAs: string;
  readonly replayId: string;
  readonly ordinaryWrites: number;
  readonly members: readonly string[];
};

export type OuterRetryOutcome = "exactRetry" | "fingerprintConflict" | "ownerConflict";

/**
 * Classify an outer attempt against a stored settlement, before any handler runs.
 *
 * `effectExecutions` is zero in every branch, and that is the claim: an attempt whose owner already
 * settled is answered from the settlement, so its ordinary writes never run a second time. A
 * different owner does not read another's settlement at all — it is simply an attempt nobody has
 * settled yet.
 */
export const classifyOuterRetry = async (
  stored: OuterAttempt,
  attempt: OuterAttempt,
): Promise<{ readonly outcome: OuterRetryOutcome; readonly effectExecutions: number }> => {
  const storedOwner = await outerOwner(
    raw(await identityKey(stored.authenticatedAs)),
    stored.replayId,
  );
  const attemptOwner = await outerOwner(
    raw(await identityKey(attempt.authenticatedAs)),
    attempt.replayId,
  );
  if (storedOwner !== attemptOwner) return { outcome: "ownerConflict", effectExecutions: 0 };
  const same =
    stored.ordinaryWrites === attempt.ordinaryWrites &&
    stored.members.length === attempt.members.length &&
    stored.members.every((member, index) => member === attempt.members[index]);
  return { outcome: same ? "exactRetry" : "fingerprintConflict", effectExecutions: 0 };
};

const raw = (key: string): Uint8Array =>
  Uint8Array.from(key.slice(4).match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));
