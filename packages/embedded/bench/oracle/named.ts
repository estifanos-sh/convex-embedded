/**
 * Which function a client's call runs, and what its optimistic update reads, beside Convex's own
 * `ConvexReactClient` over a socket that records what it sends (docs/spec/runtime/client.yaml,
 * Copied, Watched): one call made of each, whose reference or arguments answer otherwise read again
 * or are changed once it is made.
 */
import type { OptimisticLocalStore } from "convex/browser";
import { ConvexReactClient } from "convex/react";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { functionName } from "../../src/client/service";
import type { FunctionReference as Taken } from "../../src/client/functions";
import { errorMessage } from "../../src/lib/error";
import { Hosts } from "./hosts";

type Args = Record<string, Value>;
type Verb = "query" | "mutation" | "action" | "watch";
type Client = Pick<ConvexReactClient, "query" | "mutation" | "action" | "watchQuery">;
type Kind = "query" | "mutation" | "action";

const NAME = Symbol.for("functionName");

/** Convex's client's socket, open at once, which tells `sent` each function it is sent. */
const recording = (sent: (name: string) => void): typeof WebSocket => {
  class Recorder {
    onopen: (() => void) | undefined;
    onclose: ((event: object) => void) | undefined;
    readonly readyState = 1;
    constructor() {
      void Promise.resolve().then(() => this.onopen?.());
    }
    send(text: string): void {
      const message: unknown = JSON.parse(text);
      const added: unknown = Reflect.get(Object(message), "modifications");
      for (const each of Array.isArray(added) ? added : [message]) {
        const name: unknown = Reflect.get(Object(each), "udfPath");
        if (typeof name === "string") sent(name);
      }
    }
    close(): void {
      void Promise.resolve().then(() => this.onclose?.({ code: 1000, reason: "" }));
    }
  }
  const held: typeof WebSocket = Reflect.apply((input: typeof WebSocket) => input, undefined, [
    Recorder,
  ]);
  return held;
};

/** A call, what its caller changes once it is made, and what its getters and its update saw. */
interface Asked {
  readonly ref: object;
  readonly args?: Args;
  readonly saw: unknown[];
  readonly change?: () => void;
  readonly update?: (store: OptimisticLocalStore) => void;
}

/** `reference` typed as Convex's reference to a function of `Of`'s kind. */
const typed = <Of extends Kind>(reference: object): FunctionReference<Of, "public", Args> => {
  const held: FunctionReference<Of, "public", Args> = Reflect.apply(
    (input: FunctionReference<Of, "public", Args>) => input,
    undefined,
    [reference],
  );
  return held;
};
const fresh = (): object => ({ ...makeFunctionReference("notes:first") });
const second = (ref: object): void => {
  Reflect.set(ref, NAME, "notes:second");
};

/** A reference whose name each read makes another, `saw` told of each. */
const shifting = (saw: unknown[]): object =>
  Object.defineProperty({}, NAME, { get: () => `notes:read${saw.push("name")}` });

/** Its caller's reference, made another function's once the call is made. */
const later = (): Asked => {
  const ref = fresh();
  return { ref, saw: [], change: () => second(ref) };
};

const shifted = (): Asked => {
  const saw: unknown[] = [];
  return { ref: shifting(saw), saw };
};

/** Arguments whose getter makes the reference another function's. */
const argued = (): Asked => {
  const ref = fresh();
  const args = {
    get n() {
      second(ref);
      return 1;
    },
  };
  return { ref, args, saw: [] };
};

/** An optimistic update that makes the reference another function's. */
const updated = (): Asked => {
  const ref = fresh();
  return { ref, saw: [], update: () => second(ref) };
};

/** An optimistic `getQuery` whose argument counts its reads, of a query set at the first's. */
const counted = (): Asked => {
  const saw: unknown[] = [];
  const query = makeFunctionReference<"query", Args, string>("notes:listed");
  const update = (store: OptimisticLocalStore) => {
    let reads = 0;
    store.setQuery(query, { deep: { n: 1 } }, "set");
    const deep = {
      get n() {
        reads += 1;
        return reads;
      },
    };
    saw.push(store.getQuery(query, { deep }) ?? "unset", reads);
  };
  return { ref: fresh(), saw, update };
};

/** An optimistic `setQuery`, then `getQuery`, whose reference's name each read makes another. */
const reread = (): Asked => {
  const saw: unknown[] = [];
  const update = (store: OptimisticLocalStore) => {
    store.setQuery(typed<"query">(shifting(saw)), {}, 1);
    saw.push(store.getQuery(makeFunctionReference<"query", Args>("notes:read3"), {}) ?? "unset");
    saw.push(store.getAllQueries(makeFunctionReference<"query", Args>("notes:read3")).length);
    store.getQuery(typed<"query">(shifting(saw)), {});
  };
  return { ref: fresh(), saw, update };
};

/** An optimistic `getQuery` of an array's hole, of a query set at its null. */
const holed = (): Asked => {
  const saw: unknown[] = [];
  const query = makeFunctionReference<"query", Args, string>("notes:listed");
  const update = (store: OptimisticLocalStore) => {
    store.setQuery(query, { list: [null, 1] }, "set");
    const list: number[] = [];
    list[1] = 1;
    try {
      saw.push(store.getQuery(query, { list }) ?? "unset");
    } catch (error) {
      saw.push(errorMessage(error));
    }
  };
  return { ref: fresh(), saw, update };
};

/** An optimistic update's reads of a reference whose name's getter throws, and of one unnamed. */
const unnamed = (): Asked => {
  const saw: unknown[] = [];
  const throwing = Object.defineProperty({}, NAME, {
    get: () => {
      throw new RangeError("name was read");
    },
  });
  const update = (store: OptimisticLocalStore) => {
    for (const ref of [throwing, {}])
      for (const read of [
        () => store.getQuery(typed<"query">(ref), {}),
        () => store.getAllQueries(typed<"query">(ref)),
        () => store.setQuery(typed<"query">(ref), {}, 1),
      ])
        try {
          saw.push(read() ?? "unset");
        } catch (error) {
          saw.push(error instanceof RangeError ? "getter threw" : "refused");
        }
  };
  return { ref: fresh(), saw, update };
};

const CALLS = { later, shifted, argued } as const;
const UPDATES = { updated, counted, reread, holed, unnamed } as const;

export class Named {
  /** `asked` made of `client`, its failure told to `failed`. */
  static #call(client: Client, verb: Verb, asked: Asked, failed: (error: unknown) => void): void {
    const { ref, args = {}, change, update } = asked;
    switch (verb) {
      case "query":
        client.query(typed<"query">(ref), args).catch(failed);
        break;
      case "mutation":
        client
          .mutation(
            typed<"mutation">(ref),
            args,
            update === undefined ? {} : { optimisticUpdate: update },
          )
          .catch(failed);
        break;
      case "action":
        client.action(typed<"action">(ref), args).catch(failed);
        break;
      case "watch": {
        const watch = client.watchQuery(typed<"query">(ref), args);
        change?.();
        watch.onUpdate(() => {});
      }
    }
    change?.();
  }

  static async #convex(verb: Verb, asked: Asked): Promise<string> {
    const { promise, resolve } = Promise.withResolvers<string>();
    const client = new ConvexReactClient("https://oracle.convex.cloud", {
      webSocketConstructor: recording(resolve),
      logger: false,
    });
    Named.#call(client, verb, asked, () => {});
    const name = await promise;
    await client.close();
    return JSON.stringify([name, asked.saw]);
  }

  static async #embedded(launches: boolean, verb: Verb, asked: Asked): Promise<string> {
    const { promise, resolve } = Promise.withResolvers<string>();
    const client = Hosts.client(launches, (ref: Taken) => resolve(functionName(ref)));
    Named.#call(client, verb, asked, (error) => resolve(errorMessage(error)));
    const name = await promise;
    await client.close();
    return JSON.stringify([name, asked.saw]);
  }

  /** Each way a client ran another function, or its update read otherwise, than Convex's. */
  async run(): Promise<string[]> {
    const failures: string[] = [];
    for (const launches of [false, true])
      for (const verb of ["query", "mutation", "action", "watch"] as const)
        for (const [name, make] of Object.entries(
          verb === "mutation" ? { ...CALLS, ...UPDATES } : CALLS,
        )) {
          const expect = await Named.#convex(verb, make());
          const got = await Named.#embedded(launches, verb, make());
          if (got !== expect)
            failures.push(
              `${verb} of a client ${launches ? "that launches" : "given"} its runner, ${name}, ran and saw ${got}, where Convex's own client sends and sees ${expect}`,
            );
        }
    return failures;
  }
}
