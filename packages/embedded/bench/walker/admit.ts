/**
 * `walker admit <trace.json> [plain]`: the admit domain's TypeScript port. It replays a trace
 * `lake exe oracle admit gen` drew (`lean/Oracle/Admit.lean`) through the deployment's step
 * (`src/component/chunked/admit.ts`), one record's state each, and prints the line
 * `lake exe oracle admit check` prints for each event: the record, the state its step led to and
 * the step's effects. `plain`, the control, finds every held field taken: a port that admits
 * whatever a record carries.
 */
import { readFileSync } from "node:fs";

import { EmbeddedInvariantError } from "../../src/lib/error";
import {
  Admit,
  type Cause,
  type Check,
  type Corrected,
  type Effect,
  type Event,
  type Fielded,
  INADMISSIBLE,
  INVARIANT,
  type Prep,
  REJECTED,
  type State,
  type Verdict,
  type View,
  type Wrote,
} from "../../src/component/chunked/admit";

type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`admit trace: ${what}`);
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

const text = (json: Json | undefined): string =>
  typeof json === "string" ? json : broken("a name it lacks");

const decodeCode = (name: string): string => {
  switch (name) {
    case "invariant":
      return INVARIANT;
    case "rejected":
      return REJECTED;
    case "inadmissible":
      return INADMISSIBLE;
    default:
      return broken(`no code ${name}`);
  }
};

const codeJson = (code: string): Json => {
  switch (code) {
    case INVARIANT:
      return "invariant";
    case REJECTED:
      return "rejected";
    case INADMISSIBLE:
      return "inadmissible";
    default:
      return broken(`no code ${code}`);
  }
};

const decodeCheck = (name: string): Check => {
  switch (name) {
    case "raw":
    case "crowded":
    case "unnamed":
    case "held":
    case "taken":
      return { kind: name };
    case "span":
    case "item":
    case "untied":
      return { kind: name, said: name };
    default:
      return name.startsWith("fold-")
        ? { kind: "fold", code: decodeCode(name.slice("fold-".length)) }
        : broken(`no check ${name}`);
  }
};

const checkJson = (check: Check): Json => {
  switch (check.kind) {
    case "fold":
      return `fold-${text(codeJson(check.code))}`;
    default:
      return check.kind;
  }
};

const decodeView = (name: string): View => {
  switch (name) {
    case "current":
    case "stale":
      return name;
    default:
      return broken(`no view ${name}`);
  }
};

const decodePrep = (name: string): Prep => {
  switch (name) {
    case "again":
    case "over":
    case "fresh":
      return name;
    default:
      return broken(`no prep ${name}`);
  }
};

const decodeWrote = (name: string): Wrote => {
  switch (name) {
    case "none":
    case "kept":
    case "other":
      return name;
    default:
      return broken(`no write ${name}`);
  }
};

const decodeCorrected = (name: string): Corrected => {
  switch (name) {
    case "minted":
    case "unread":
      return name;
    default:
      return broken(`no correction ${name}`);
  }
};

const decodeFielded = (op: readonly Json[], plain: boolean): Fielded => {
  const kind = text(op[2]);
  if (plain) return { kind: "checked", check: { kind: "taken" }, view: "current" };
  switch (kind) {
    case "unheld":
    case "restored":
    case "unreached":
      return { kind };
    case "checked":
      return {
        kind,
        check: decodeCheck(text(op[3])),
        view: decodeView(text(op[4])),
      };
    default:
      return broken(`no field ${kind}`);
  }
};

const decodeEvent = (op: readonly Json[], plain: boolean): Event => {
  const kind = text(op[0]);
  switch (kind) {
    case "prepare":
      return { kind, prep: decodePrep(text(op[2])) };
    case "field":
      return { kind, fielded: decodeFielded(op, plain) };
    case "wrote":
      return { kind, wrote: decodeWrote(text(op[2])) };
    case "corrected":
      return { kind, corrected: decodeCorrected(text(op[2])) };
    case "ready":
    case "ran":
    case "unrun":
    case "answer":
    case "reject":
    case "drop":
      return { kind };
    default:
      return broken(`no op ${kind}`);
  }
};

const verdictsJson = (verdicts: readonly Verdict[]): Json => [...verdicts];

const causeJson = (cause: Cause): Json => {
  switch (cause.kind) {
    case "admit":
      return ["admit", checkJson(cause.check), cause.view];
    default:
      return cause.kind;
  }
};

const stateJson = (state: State): Json => {
  switch (state.kind) {
    case "judging":
    case "correcting":
    case "judged":
      return [state.kind, verdictsJson(state.verdicts)];
    case "refused":
    case "rejected":
      return [state.kind, codeJson(state.code), causeJson(state.cause)];
    default:
      return state.kind;
  }
};

const effectJson = (effect: Effect): Json => {
  switch (effect.kind) {
    case "refuse":
    case "reject":
      return [effect.kind, codeJson(effect.code), causeJson(effect.cause)];
    case "log":
      return ["log", effect.verdict];
    case "correct":
      return ["correct", effect.wrote];
    case "answer":
      return ["answer", verdictsJson(effect.verdicts)];
    default:
      return effect.kind;
  }
};

export class AdmitTrace {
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
      const { state, effects } = new Admit(states[record]).step(decodeEvent(op, plain));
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
