/**
 * `walker outcome <trace.json> [plain]`: the outcome domain's TypeScript port. It replays a trace
 * `lake exe oracle outcome gen` drew (`lean/Oracle/Outcome.lean`) through the deployment's step
 * (`src/component/outcome.ts`), one record's state each, and prints the line
 * `lake exe oracle outcome check` prints for each event: the record, the state its step led to
 * and the step's effects. `plain`, the control, answers every run `merge`: a port that applies
 * a record whatever its run did.
 */
import { readFileSync } from "node:fs";

import { EmbeddedInvariantError } from "../../src/lib/error";
import {
  type Admit,
  type Answer,
  type Code,
  type Effect,
  type Event,
  Outcome,
  type Position,
  type Ran,
  type State,
  type Verdict,
} from "../../src/component/outcome";
import type { Settled } from "../../src/component/sequenced/answers";

type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`outcome trace: ${what}`);
};

const decodeJson = (input: unknown): Json => {
  if (input === null || typeof input === "boolean" || typeof input === "string") return input;
  if (typeof input === "number") return input;
  if (Array.isArray(input)) return input.map(decodeJson);
  if (typeof input === "object" && input !== null)
    return Object.fromEntries(
      Object.entries(input).map(([key, value]) => [key, decodeJson(value)]),
    );
  return broken("a trace that is not JSON");
};

const flag = (json: Json | undefined): boolean =>
  typeof json === "boolean" ? json : broken("a flag it lacks");

const text = (json: Json | undefined): string =>
  typeof json === "string" ? json : broken("a name it lacks");

const decodeVerdict = (name: string): Verdict | undefined =>
  name === "merge" || name === "head" || name === "none" ? name : undefined;

const decodeSettled = (name: string): Settled | undefined =>
  decodeVerdict(name) ?? (name === "rejected" || name === "limitExceeded" ? name : undefined);

const decodePosition = (name: string): Position => {
  const receipt = decodeSettled(name);
  if (receipt !== undefined) return { kind: "receipted", receipt };
  switch (name) {
    case "retired":
    case "other":
    case "next":
    case "past":
      return { kind: name };
    default:
      return broken(`no position ${name}`);
  }
};

const decodeRan = (name: string): Ran => {
  const verdict = decodeVerdict(name);
  if (verdict !== undefined) return { kind: "wrote", verdict };
  switch (name) {
    case "threw":
      return { kind: "threw", fits: true };
    case "oversized":
      return { kind: "threw", fits: false };
    case "limit":
      return { kind: "limit" };
    default:
      return broken(`no run ${name}`);
  }
};

const decodeEvent = (op: readonly Json[], plain: boolean): Event => {
  const kind = text(op[0]);
  switch (kind) {
    case "send":
      return { kind, over: flag(op[2]) };
    case "admit": {
      const admit: Admit = {
        bound: flag(op[2]),
        after: flag(op[3]),
        position: decodePosition(text(op[4])),
        behind: flag(op[5]),
        stale: flag(op[6]),
      };
      return { kind, admit };
    }
    case "ran":
      return { kind, ran: plain ? { kind: "wrote", verdict: "merge" } : decodeRan(text(op[2])) };
    case "deliver":
      return { kind, gap: flag(op[2]), asked: flag(op[3]) };
    case "fail":
    case "close":
      return { kind, alone: flag(op[2]) };
    case "lose":
    case "replay":
    case "rotate":
      return { kind };
    default:
      return broken(`no op ${kind}`);
  }
};

const codeJson = (code: Code): Json => code;

/** An answer as the model spells it. */
const answerJson = (answer: Answer): Json => {
  switch (answer) {
    case "merge":
    case "head":
    case "none":
      return ["applied", answer];
    case "rejected":
      return ["refused", "rejected"];
    case "limitExceeded":
      return ["refused", "inadmissible"];
    case "reclaimed":
      return ["refused", "reclaimed"];
    case "acked":
    case "clock":
    case "unbound":
      return answer;
    case "out-of-order":
      return "outOfOrder";
    default:
      return broken("an answer the model has no name for");
  }
};

const stateJson = (state: State): Json => {
  switch (state.kind) {
    case "queued":
    case "stub":
    case "forgotten":
    case "ended":
      return state.kind;
    case "wire":
      switch (state.wire.kind) {
        case "sent":
        case "running":
          return [state.wire.kind, state.entry];
        case "answered":
          return ["answered", state.entry, answerJson(state.wire.answer)];
        default:
          return broken("a wire the model has no name for");
      }
    case "applied":
      return ["applied", state.verdict];
    case "refused":
      return ["refused", codeJson(state.code)];
    default:
      return broken("a state the model has no name for");
  }
};

const effectJson = (effect: Effect): Json => {
  switch (effect.kind) {
    case "apply":
      return ["apply", effect.verdict];
    case "archive":
      return ["archive", effect.code];
    default:
      return effect.kind;
  }
};

export class OutcomeTrace {
  static run(this: void, path: string, plain: boolean): void {
    const trace = decodeJson(JSON.parse(readFileSync(path, "utf8")));
    const ops =
      trace !== null && typeof trace === "object" && !Array.isArray(trace) ? trace.ops : undefined;
    if (!Array.isArray(ops)) broken("a trace with no ops");
    const states: State[] = [];
    for (const [step, op] of (Array.isArray(ops) ? ops : []).entries()) {
      if (!Array.isArray(op)) return broken("an op that is not a list");
      const record = op[1];
      if (typeof record !== "number") return broken("an op naming no record");
      const { state, effects } = new Outcome(states[record] ?? { kind: "queued" }).step(
        decodeEvent(op, plain),
      );
      states[record] = state;
      const line: Json = {
        step,
        record,
        state: stateJson(state),
        effects: effects.map(effectJson),
      };
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
  }
}
