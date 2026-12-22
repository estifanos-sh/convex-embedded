/**
 * What a client hands its runner for a call's arguments (docs/spec/runtime/client.yaml, Copied),
 * beside what convex-js's own `convexToJson` reads of the same arguments and keeps of them: a
 * client of each host's kind, one given its runner, as a page's and a thread's are, and one that
 * launches it, as a process's is. What it hands is read as it stands and as a worker's message
 * port delivers it, whose clone keeps only what an enumeration names and refuses a function.
 */
import { MessageChannel, receiveMessageOnPort } from "node:worker_threads";

import { convexToJson, type Value } from "convex/values";
import { makeFunctionReference } from "convex/server";

import {
  type ClientState,
  EmbeddedClient,
  type EmbeddedClientOptions,
  type EmbeddedRunner,
} from "../../src/client/client";
import { Trace } from "../../src/client/trace";
import { errorMessage } from "../../src/lib/error";
import { Signal } from "../../src/lib/signal";

type Args = Record<string, Value>;
type Verb = "query" | "mutation" | "action";

/** A client that launches `runner` itself, so a call waits for it. */
class Launching extends EmbeddedClient {
  constructor(
    options: EmbeddedClientOptions,
    private readonly launching: EmbeddedRunner,
  ) {
    super(options);
  }

  protected override async launch(): Promise<ClientState> {
    const { launching: runner } = this;
    return await Promise.resolve({
      close: async () => {},
      release: async () => {},
      runner,
      persisted: runner.persisted,
    });
  }
}

/** Arguments, the names their getters were read under, in order, and what changes them. */
interface Asked {
  readonly args: Args;
  readonly read: readonly string[];
  readonly change?: () => void;
}

const typed = (args: object): Args => {
  const held: Args = Reflect.apply((input: Args) => input, undefined, [args]);
  return held;
};

/** Getters of both levels, written out of name order, each answering how many were read. */
const ordered = (): Asked => {
  const read: string[] = [];
  const leaf = (name: string) => ({
    get n() {
      return read.push(name);
    },
  });
  const args = {
    get z() {
      read.push("z");
      return leaf("z.n");
    },
    get a() {
      read.push("a");
      return leaf("a.n");
    },
    list: [leaf("list.0"), leaf("list.1")],
  };
  return { args: typed(args), read };
};

/** No Convex value under `a`, and under `z`, written before it, a throw. */
const refused = (): Asked => {
  const read: string[] = [];
  const args = {
    z: {
      get n(): never {
        read.push("z");
        throw new RangeError("z was read");
      },
    },
    a: {
      get n() {
        read.push("a");
        return 2n ** 64n;
      },
    },
  };
  return { args: typed(args), read };
};

/** Frozen, though its getters answer otherwise each time, one before an absent field. */
const sealed = (): Asked => {
  const read: string[] = [];
  const count = (name: string) => () => read.push(name);
  const inner = Object.freeze(
    Object.defineProperty({}, "n", { enumerable: true, get: count("n") }),
  );
  const list = Object.freeze(Object.defineProperty([0], 0, { enumerable: true, get: count("0") }));
  const args = Object.defineProperty({ inner, list }, "own", {
    enumerable: true,
    get: count("own"),
  });
  Reflect.set(args, "absent", undefined);
  return { args: typed(Object.freeze(args)), read };
};

/** A frozen array whose element is a getter no enumeration names. */
const hidden = (): Asked => {
  const read: string[] = [];
  const list = Object.defineProperty([0], 0, { enumerable: false, get: () => read.push("0") });
  return { args: typed({ list: Object.freeze(list) }), read };
};

/** A frozen array whose element is data no enumeration names, which a worker's clone leaves out. */
const unlisted = (): Asked => {
  const list = Object.defineProperty([7], 0, { enumerable: false });
  return { args: typed({ list: Object.freeze(list) }), read: [] };
};

/** A frozen array with a function under a name, which convex-js never reads. */
const named = (): Asked => {
  const list = Object.freeze(Object.assign([7], { extra: () => null }));
  return { args: typed({ list }), read: [] };
};

/** An array that grows as its element is read, which its length was taken before. */
const growing = (): Asked => {
  const read: string[] = [];
  const list = [0];
  Object.defineProperty(list, 0, {
    enumerable: true,
    get: () => {
      list.push(2);
      return read.push("0");
    },
  });
  return { args: typed({ list }), read };
};

/** Plain arguments, every level of which their caller changes once it called. */
const changed = (): Asked => {
  const args = {
    text: "asked",
    list: ["asked"],
    deep: { text: "asked" },
    bytes: new ArrayBuffer(1),
  };
  const change = () => {
    args.text = "changed";
    args.list[0] = "changed";
    args.deep.text = "changed";
    new Uint8Array(args.bytes)[0] = 1;
  };
  return { args, read: [], change };
};

const CASES = { ordered, refused, sealed, hidden, unlisted, named, growing, changed } as const;

export class Passed {
  readonly #handed: unknown[] = [];

  #runner(): EmbeddedRunner {
    const take = async (_ref: unknown, args: unknown) => {
      this.#handed.push(args);
      return await Promise.resolve(null);
    };
    const runner = {
      local: { configured: false },
      persisted: new Signal(true),
      trace: new Trace("oracle"),
      hosted: () => false,
      query: take,
      mutation: take,
      action: take,
    };
    const held: EmbeddedRunner = Reflect.apply((input: EmbeddedRunner) => input, undefined, [
      runner,
    ]);
    return held;
  }

  static async #call(client: EmbeddedClient, verb: Verb, args: Args): Promise<unknown> {
    const name = "notes:passed";
    switch (verb) {
      case "query":
        return await client.query(makeFunctionReference<"query", Args>(name), args);
      case "mutation":
        return await client.mutation(makeFunctionReference<"mutation", Args>(name), args);
      case "action":
        return await client.action(makeFunctionReference<"action", Args>(name), args);
    }
  }

  /** What convex-js sends of `args`, or its refusal's words. */
  static #sent(args: () => Args): string {
    try {
      return JSON.stringify(convexToJson(args()));
    } catch (error) {
      return errorMessage(error);
    }
  }

  /** `value` as a worker's port delivers it. */
  static #delivered(value: unknown): unknown {
    const { port1, port2 } = new MessageChannel();
    try {
      port1.postMessage({ value });
      return Reflect.get(Object(receiveMessageOnPort(port2)?.message), "value");
    } finally {
      port1.close();
    }
  }

  /** Each way a verb of a client handed its runner other arguments than convex-js sends. */
  async run(): Promise<string[]> {
    const failures: string[] = [];
    for (const launches of [false, true])
      for (const verb of ["query", "mutation", "action"] as const)
        for (const [name, make] of Object.entries(CASES)) {
          const convex = make();
          const sent = Passed.#sent(() => convex.args);
          const expect = JSON.stringify([sent, sent, convex.read]);
          const runner = this.#runner();
          const client = launches ? new Launching({}, runner) : new EmbeddedClient({ runner });
          this.#handed.length = 0;
          const { args, read, change } = make();
          const called = Passed.#call(client, verb, args).then(() => undefined, errorMessage);
          change?.();
          const failed = await called;
          const [handed, cloned] = [
            (value: unknown) => value,
            (value: unknown) => Passed.#delivered(value),
          ].map((through) => Passed.#sent(() => typed(Object(through(this.#handed[0])))));
          // Convex's words of a refusal, which the device's follow with their path.
          const refusal =
            failed === undefined ? undefined : failed.includes(sent) ? sent : `refused: ${failed}`;
          const got = JSON.stringify([refusal ?? handed, refusal ?? cloned, read]);
          await client.close();
          if (got !== expect)
            failures.push(
              `${verb} of a client ${launches ? "that launches" : "given"} its runner, its arguments ${name}, handed, had cloned and read ${got}, where convex-js's convexToJson sends and reads ${expect}`,
            );
        }
    return failures;
  }
}
