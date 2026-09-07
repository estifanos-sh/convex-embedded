import type { DeliveryOutcome, TransitionScenario } from "../../src/conformance.js";
import { encodeGroup } from "./reference-codec.js";
import type { ConformanceSubject } from "./subject.js";

export function attemptBytes(scenario: TransitionScenario, attemptId: string): Uint8Array {
  const attempt = scenario.attempts.find(({ id }) => id === attemptId);
  if (attempt === undefined) throw new Error(`unknown attempt ${attemptId}`);
  return encodeGroup(attempt.group);
}

export function deliverAttempt(
  subject: ConformanceSubject,
  scenario: TransitionScenario,
  attemptId: string,
): DeliveryOutcome {
  return subject.deliver(attemptBytes(scenario, attemptId));
}
