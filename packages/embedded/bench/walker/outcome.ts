/**
 * `walker outcome <trace.json> [plain]`: the outcome domain's TypeScript port. It replays a trace
 * `oracle outcome gen` drew (`lean/Oracle/Outcome.lean`) through the deployment's step
 * (`src/component/outcome.ts`), one record's state each, and prints the line
 * `oracle outcome check` prints for each event: the record, the state its step led to and the
 * step's effects. A failed or closed call carries the record alone, as the model's does.
 * `plain`, the control, answers every run `merge`: a port that applies a record whatever its run
 * did.
 */
import { readFileSync } from "node:fs";

import { EmbeddedInvariantError } from "../../src/lib/error";
import {
  type Admit,
  type Answer,
  type Code,
  type Effect,
  type Entry,
  type Event,
  Outcome,
  type Ran,
  type Refusal,
  type State,
  type Verdict,
} from "../../src/component/outcome";

type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`outcome trace: ${what}`);
};

const decodeJson = (input: unknown): Json => {
  if (
    input === null ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    typeof input === "number"
  )
    return input;
  if (Array.isArray(input)) return input.map(decodeJson);
  if (typeof input === "object")
    return Object.fromEntries(
      Object.entries(input).map(([key, value]) => [key, decodeJson(value)]),
    );
  return broken("a trace that is not JSON");
};

const text = (json: Json | undefined): string =>
  typeof json === "string" ? json : broken("a name it lacks");

const decodeVerdict = (name: string): Verdict | undefined =>
  name === "merge" || name === "head" || name === "none" ? name : undefined;

const decodeAdmit = (name: string): Admit => {
  switch (name) {
    case "unbound":
    case "after":
    case "retired":
    case "other":
    case "taken":
    case "past":
    case "behind":
    case "sealed":
    case "next":
      return { kind: name };
    case "merge":
    case "head":
    case "none":
    case "rejected":
    case "limitExceeded":
      return { kind: "receipted", receipt: { outcome: name } };
    default:
      return broken(`no admission ${name}`);
  }
};

const decodeRan = (name: string): Ran => {
  const verdict = decodeVerdict(name);
  if (verdict !== undefined) return { kind: "wrote", verdict };
  switch (name) {
    case "threw":
    case "oversized":
    case "limit":
      return { kind: name };
    default:
      return broken(`no run ${name}`);
  }
};

const decodeEvent = (op: readonly Json[], plain: boolean): Event => {
  const kind = text(op[0]);
  switch (kind) {
    case "send":
    case "ask":
    case "past":
    case "lose":
    case "replay":
    case "rotate":
    case "hold":
    case "pass":
      return { kind };
    case "admit":
      return { kind, admit: decodeAdmit(text(op[2])) };
    case "ran":
      return { kind, ran: plain ? { kind: "wrote", verdict: "merge" } : decodeRan(text(op[2])) };
    case "deliver":
      return { kind, gap: typeof op[2] === "boolean" ? op[2] : broken("a gap it lacks") };
    case "fail":
    case "close":
      return { kind, alone: true };
    default:
      return broken(`no op ${kind}`);
  }
};

const refusalCode = (refusal: Refusal): Code =>
  refusal === "rejected" ? "rejected" : "inadmissible";

/** An answer as the model spells it. */
const answerJson = (answer: Answer): Json => {
  switch (answer) {
    case "merge":
    case "head":
    case "none":
      return ["applied", answer];
    case "rejected":
    case "limitExceeded":
      return ["refused", refusalCode(answer)];
    case "reclaimed":
      return ["refused", "reclaimed"];
    case "acked":
    case "clock":
    case "unbound":
    case "taken":
    case "held":
      return answer;
    case "out-of-order":
      return "outOfOrder";
    default:
      return broken("an answer the model has no name for");
  }
};

const entryJson = (entry: Entry): Json =>
  entry.kind === "stub" ? ["stub", entry.refusal] : entry.kind;

const stateJson = (state: State): Json => {
  switch (state.kind) {
    case "queued":
    case "forgotten":
    case "ended":
    case "parked":
      return state.kind;
    case "stub":
      return ["stub", state.refusal];
    case "wire":
      return state.wire.kind === "answered"
        ? ["answered", entryJson(state.entry), answerJson(state.wire.answer)]
        : [state.wire.kind, entryJson(state.entry)];
    case "applied":
      return ["applied", state.verdict];
    case "refused":
      return ["refused", state.code];
    default:
      return broken("a state the model has no name for");
  }
};

const effectJson = (effect: Effect): Json => {
  switch (effect.kind) {
    case "answer":
      return ["answer", answerJson(effect.answer)];
    case "refuse":
      return ["refuse", refusalCode(effect.outcome)];
    case "apply":
      return ["apply", effect.verdict];
    case "archive":
      return ["archive", effect.code];
    default:
      return effect.kind;
  }
};

export class OutcomeReplay {
  static run(args: readonly string[]): void {
    const [path, control] = args;
    if (path === undefined) return broken("no trace path");
    const trace = decodeJson(JSON.parse(readFileSync(path, "utf8")));
    const ops =
      !Array.isArray(trace) && typeof trace === "object" && trace !== null ? trace.ops : [];
    if (!Array.isArray(ops)) return broken("a trace holding no ops");
    const states: Outcome[] = [];
    for (const [step, op] of ops.entries()) {
      if (!Array.isArray(op)) return broken("an op that is not a list");
      const record = op[1];
      if (typeof record !== "number") return broken("an op naming no record");
      while (states.length <= record) states.push(new Outcome({ kind: "queued" }));
      const { state, effects } = (states[record] ?? broken("a record")).step(
        decodeEvent(op, control === "plain"),
      );
      states[record] = new Outcome(state);
      process.stdout.write(
        `${JSON.stringify({ step, record, state: stateJson(state), effects: effects.map(effectJson) })}\n`,
      );
    }
  }
}
