/**
 * `walker pages <trace.json> [plain]`: the pages domain's TypeScript port. It replays a trace
 * `lake exe oracle pages gen` drew (`lean/Oracle/Pages.lean`) through the deployment's step
 * (`src/server/pages.ts`), one page's state each, and prints the line `lake exe oracle pages check`
 * prints for each event: the page, the state its step led to and the step's effects. `plain`, the
 * control, names every fetched answer `other`: a port that takes up whatever its page holds.
 */
import { readFileSync } from "node:fs";

import { EmbeddedInvariantError } from "../../src/lib/error";
import {
  type Answer,
  type Effect,
  type Event,
  type Names,
  Pages,
  type Read,
  type Seen,
  type State,
} from "../../src/server/pages";

type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`pages trace: ${what}`);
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

const decodeRead = (name: string): Read => {
  switch (name) {
    case "pieces":
    case "owed":
    case "moved":
    case "same":
      return { kind: name };
    case "refused":
      return { kind: name, refused: undefined };
    case "rows":
    case "whole":
      return { kind: name, rows: undefined };
    default:
      return broken(`no read ${name}`);
  }
};

const decodeSeen = (name: string): Seen => {
  switch (name) {
    case "off":
    case "drifted":
    case "taken":
    case "fenced":
    case "opened":
    case "drifts":
    case "names":
      return name;
    default:
      return broken(`no sight ${name}`);
  }
};

const decodeAnswer = (name: string): Answer => {
  switch (name) {
    case "split":
    case "holds":
      return { kind: name };
    case "refused":
      return { kind: name, refused: undefined };
    case "stands":
    case "whole":
      return { kind: "rows", part: name, rows: undefined };
    default:
      return broken(`no answer ${name}`);
  }
};

const decodeNames = (name: string): Names => {
  switch (name) {
    case "refused":
    case "refusing":
    case "held":
    case "other":
      return name;
    default:
      return broken(`no names ${name}`);
  }
};

const decodeEvent = (op: readonly Json[], plain: boolean): Event => {
  const kind = text(op[0]);
  switch (kind) {
    case "read":
      return { kind, read: decodeRead(text(op[2])) };
    case "see":
      return { kind, seen: decodeSeen(text(op[2])) };
    case "take":
      return {
        kind,
        answer: decodeAnswer(text(op[2])),
        names: plain ? "other" : decodeNames(text(op[3])),
      };
    case "desync":
    case "reach":
    case "watch":
    case "lands":
    case "ran":
    case "land":
    case "untake":
    case "discard":
    case "refuse":
      return { kind };
    default:
      return broken(`no op ${kind}`);
  }
};

const answerJson = (answer: Answer): Json => {
  switch (answer.kind) {
    case "rows":
      return answer.part;
    default:
      return answer.kind;
  }
};

const stateJson = (state: State): Json => {
  switch (state.kind) {
    case "fetched":
      return ["fetched", state.rel];
    default:
      return state.kind;
  }
};

const effectJson = (effect: Effect): Json => {
  switch (effect.kind) {
    case "answer":
      return ["answer", answerJson(effect.answer)];
    case "take":
      return ["take", effect.kept];
    default:
      return effect.kind;
  }
};

export class PagesTrace {
  static run(this: void, path: string, plain: boolean): void {
    const trace = decodeJson(JSON.parse(readFileSync(path, "utf8")));
    const ops =
      trace !== null && typeof trace === "object" && !Array.isArray(trace) ? trace.ops : undefined;
    if (!Array.isArray(ops)) broken("a trace with no ops");
    const states: State[] = [];
    for (const [step, op] of (Array.isArray(ops) ? ops : []).entries()) {
      if (!Array.isArray(op)) return broken("an op that is not a list");
      const page = op[1];
      if (typeof page !== "number") return broken("an op naming no page");
      const { state, effects } = new Pages(states[page] ?? { kind: "watched" }).step(
        decodeEvent(op, plain),
      );
      states[page] = state;
      const line: Json = { step, page, state: stateJson(state), effects: effects.map(effectJson) };
      process.stdout.write(`${JSON.stringify(line)}\n`);
    }
  }
}
