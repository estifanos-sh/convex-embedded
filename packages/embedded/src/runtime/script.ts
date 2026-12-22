import { convexToJson, jsonToConvex, type Value } from "convex/values";

import { commitTsPlaceholder } from "../lib/commit";
import { serialized } from "../lib/error";
import { Context } from "./context/context";
import { Handouts } from "./context/handouts";
import { Op } from "./context/port";
import { refusal } from "./context/values";
import type { Globals } from "./globals/globals";
import { devtools, DEVTOOLS } from "./devtools";
import { Keys, KEYS } from "./keys";
import { type Hosted, Registry } from "./registry";
import type { Placed, Steps } from "./engine";
import type { Encoded } from "../../../../docs/spec/runtime/engine.yaml";
import type { Installed, Recorded } from "../../../../docs/spec/runtime/shim.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Recorded} {@link Installed} */
export class Script {
  constructor(readonly globals: Globals) {}

  /** {@link Recorded} {@link Installed} */
  start(files: Record<string, string>, hosted: Hosted): void {
    const natives = this.globals.engine.natives.module;
    const registry = new Registry(
      files,
      (file) => natives.evaluate(file),
      { [DEVTOOLS]: devtools, [KEYS]: new Keys(this.globals.port).module },
      hosted,
    );
    const commitTs = commitTsPlaceholder;
    const context = new Context(
      this.globals.port,
      this.globals.engine.natives.random,
      registry,
      commitTs,
    );
    globalThis.__script = {
      run: async (name, args) => {
        const registered = registry.resolve(name);
        const handouts = registered.kind === "query" ? new Handouts() : undefined;
        let ran: unknown;
        try {
          ran = await Promise.resolve(
            registered.handler(
              handouts === undefined
                ? context.for(registered)
                : context.for(registered, 0, handouts),
              args,
            ),
          );
        } catch (thrown) {
          throw serialized(thrown);
        }
        return handouts === undefined ? ran : this.#returned(handouts, ran);
      },
      describe: () => registry.describe(),
      invalid: (value) => refusal(value)?.message ?? "",
      decoded: (text) => jsonToConvex(JSON.parse(text)),
      mapped: Script.#mapped,
      joined: Script.#joined,
      commitTs,
    };
  }

  /** {@link Encoded} */
  static #mapped(this: void, list: Value[], root: Value, steps: Steps): unknown {
    const placed = steps.reduce<Value>((held, step) => {
      if (typeof step === "string") return { [step]: held };
      const map = (each: (item: Value, at: number) => unknown) => [each(held, step)];
      return Object.defineProperty([], "map", { value: map });
    }, list);
    if (steps.length > 0) Object.setPrototypeOf(placed, { toJSON: () => root });
    return steps.reduceRight<unknown>(
      (held, step) => Reflect.get(Object(held), typeof step === "string" ? step : 0),
      convexToJson(placed),
    );
  }

  /** {@link Encoded} */
  static #joined(this: void, value: Value, answers: readonly Placed[]): Value | undefined {
    const whole: { json: unknown } = { json: convexToJson(value) };
    for (const [answer, steps] of answers) {
      const [last, ...under] = [...steps, "json"];
      const held = under.reduceRight<unknown>((at, step) => Reflect.get(Object(at), step), whole);
      Reflect.set(Object(held), last, answer);
    }
    const text = JSON.stringify(whole.json);
    return text === undefined ? undefined : Script.#read(text);
  }

  /** {@link Encoded} */
  static #read(this: void, text: string): Value | undefined {
    try {
      return jsonToConvex(JSON.parse(text));
    } catch {
      return undefined;
    }
  }

  /** {@link Unreturned} */
  #returned(handouts: Handouts, result: unknown): unknown {
    const { port, engine } = this.globals;
    const { shim } = engine.natives;
    const { value, ids } = handouts.returned(result, (row, root) => shim.read(row, root));
    port.sync(Op.returned, { ids });
    return value;
  }
}
