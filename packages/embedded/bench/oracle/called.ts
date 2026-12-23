/**
 * What the device's own `ctx` (`src/runtime/context`) hands the core's handler port for the calls of
 * one run, over a port that records each operation's argument as the core takes it, once and at the
 * operation's turn.
 */
import type { JSONValue } from "convex/values";

import { commitTsPlaceholder } from "../../src/lib/commit";
import type { NativePort, NativeRandom } from "../../src/runtime/engine";
import { Context } from "../../src/runtime/context/context";
import type { QueryInitializer } from "../../src/runtime/context/query";
import { Op } from "../../src/runtime/context/port";
import { Ported } from "../../src/runtime/ported";
import { Registered, Registry as Functions } from "../../src/runtime/registry";

type Call = (...args: unknown[]) => Promise<unknown>;

/** The members of a run's `ctx` a run here calls, the writing ones a mutation's. */
interface Surface {
  readonly db: {
    readonly insert: Call;
    readonly patch: Call;
    readonly replace: Call;
    readonly query: (table: string) => QueryInitializer;
  };
  readonly runQuery: Call;
  readonly runMutation: Call;
  readonly scheduler: { readonly runAfter: Call };
  readonly storage: { readonly store: Call };
}

export class Called implements NativePort, NativeRandom {
  /** Each operation's number and argument, in the order the core took them. */
  readonly taken: { op: number; argument: JSONValue }[] = [];
  /** How many seeds the run drew for its nested calls (docs/spec/mutations/nested.yaml, Random). */
  drawn = 0;

  /** `handler` run as a `kind`'s, and every operation it made taken. */
  async run(
    handler: (ctx: unknown) => Promise<unknown>,
    kind: "query" | "mutation" | "action" = "mutation",
  ): Promise<unknown> {
    const registered = Registered.decode({ kind, handler });
    if (registered === undefined) return undefined;
    const functions = new Functions({}, () => ({}), {});
    const natives = { random: this, text: { size: (text: string) => Buffer.byteLength(text) } };
    const context = new Context(new Ported(this), natives, functions, commitTsPlaceholder);
    return await Promise.resolve(registered.handler(context.for(registered), {}));
  }

  static surface(this: void, ctx: unknown): Surface {
    const held: Surface = Reflect.apply((input: Surface) => input, undefined, [ctx]);
    return held;
  }

  /** What `op` was handed as `key`, call by call. */
  handed(op: number, key: string): unknown[] {
    return this.taken.flatMap((each) =>
      each.op === op ? [Reflect.get(Object(each.argument), key)] : [],
    );
  }

  #take(op: number, argument: string): unknown {
    const taken: JSONValue = JSON.parse(argument);
    this.taken.push({ op, argument: taken });
    if (op === Op.next) return { rows: [], done: true };
    return op === Op.nest ? { answered: null } : null;
  }

  sync(op: number, argument: string): unknown {
    return this.#take(op, argument);
  }

  async read(op: number, argument: string): Promise<unknown> {
    return await Promise.resolve(this.#take(op, argument));
  }

  async write(op: number, argument: string): Promise<unknown> {
    return await Promise.resolve(this.#take(op, argument));
  }

  async effect(op: number, argument: string): Promise<unknown> {
    return await Promise.resolve(this.#take(op, argument));
  }

  bytes(count: number): ArrayBuffer {
    this.drawn += 1;
    return new ArrayBuffer(count);
  }

  uuid(): string {
    return "";
  }

  enter(): undefined {
    return undefined;
  }

  leave(): void {}
}
