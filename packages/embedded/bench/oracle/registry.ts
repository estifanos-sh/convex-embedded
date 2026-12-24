/**
 * The deployment's functions in process, each run by its registered handler over a
 * {@link Versions} transaction as Convex runs it: the component's every module, and whatever an
 * application registers beside them (its push endpoint, its replicated functions, their
 * transports, its run and settle modules). A function's `ctx` answers `runQuery` and
 * `runMutation` in the caller's transaction, a nested mutation behind a savepoint its throw drops
 * (Convex's subtransaction), a query or mutation capped where its `transactionLimits` hand it
 * fewer index ranges, documents or bytes read than the transaction has left, the first call of
 * each function in a transaction validated before them, and one asked `useStaleSnapshot` on the
 * caller's own snapshot, which a stale read is no later than (docs/spec/runtime/meta.yaml, Stale);
 * values cross every call as Convex's JSON carries them. `scheduler.runAfter` and `runAt` insert a
 * `_scheduled_functions` row in the caller's transaction, which {@link Registry.drain} runs, each
 * in a mutation of its own, as Convex's scheduler does once the caller commits and its time is
 * due: the deployment's clock moves only at {@link Registry.elapse}.
 */
import { type GenericDocument, getFunctionAddress, type UserIdentity } from "convex/server";
import { ConvexError, convexToJson, jsonToConvex, type JSONValue, type Value } from "convex/values";

import * as chunks from "../../src/component/chunks";
import * as contracts from "../../src/component/contracts";
import * as directory from "../../src/component/directory";
import * as fields from "../../src/component/fields";
import * as keyrings from "../../src/component/keyrings";
import * as protocol from "../../src/component/protocol";
import * as replicas from "../../src/component/replicas";
import * as rev from "../../src/component/rev";
import * as rows from "../../src/component/rows";
import * as steps from "../../src/component/steps";
import {
  ApplicationError,
  EmbeddedInvariantError,
  extracted,
  serialized,
  thrownText,
} from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { LIMITS } from "../../src/lib/limits";
import { DocumentSize } from "../../src/lib/size";
import { routedAnswerCrossing, routedCrossing } from "../../src/server/batch";
import { Transport } from "../../src/server/transport";
import { Refusals } from "./refusals";
import { type Ctx, type Doc, type Handed, type Tabled, type Used, Versions } from "./store";
import { Validator } from "./validator";

type Handler = (ctx: object, args: unknown) => Promise<unknown>;

/** A run's nested calls and metrics reads, one at a time in the order it made them, as Convex's
 * isolate runs its syscalls (docs/spec/mutations/nested.yaml, Serial): a read made after a call
 * answers what the call spent (docs/spec/runtime/limits/transactions.yaml, Guarded). */
class Calls {
  #last: Promise<void> = Promise.resolve();

  /** Its turn, once the call before it ended; what is answered ends it. */
  async turn(): Promise<() => void> {
    const before = this.#last;
    const { promise, resolve } = Promise.withResolvers<void>();
    this.#last = promise;
    await before;
    return resolve;
  }
}

/** The globals a function draws from, reads its clock from (docs/spec/runtime/globals.yaml, Drawn)
 * and asks Convex through outside its `ctx`. */
class Globals {
  readonly #held = [
    { of: globalThis, key: "Convex" },
    { of: globalThis, key: "Date" },
    { of: Date, key: "now" },
    { of: Math, key: "random" },
    { of: crypto, key: "randomUUID" },
    { of: crypto, key: "getRandomValues" },
  ].map(({ of, key }) => ({ of, key, own: Reflect.getOwnPropertyDescriptor(of, key) }));

  /** `body` over these, as Convex runs a nested call: in a context of its own, whose globals are
   * the host's whatever its caller installed, once its caller's microtasks are done. */
  async run<T>(body: () => Promise<T>): Promise<T> {
    await new Promise<void>((resolve) => process.nextTick(resolve));
    const caller = new Globals();
    this.#put();
    try {
      return await body();
    } catch (error) {
      throw Registry.failed(error);
    } finally {
      caller.#put();
    }
  }

  /** `body`, a root run, then the syscalls its context installed taken off, as its isolate ends with
   * it: a registry made after it holds none of it. */
  static async root<T>(this: void, body: () => Promise<T>): Promise<T> {
    try {
      return await body();
    } finally {
      Reflect.deleteProperty(globalThis, "Convex");
    }
  }

  #put(): void {
    for (const { of, key, own } of this.#held)
      if (own === undefined) Reflect.deleteProperty(of, key);
      else Reflect.defineProperty(of, key, own);
  }
}

/** One root operation as it committed: its name, the component functions its application called,
 * the documents it read and wrote by table, and its units: the rows a pass's step covered
 * (docs/spec/fields/log.yaml, Hold, Collected), the counters a retire step passed
 * (docs/spec/mutations/admission.yaml, Retired). */
export interface Op {
  readonly name: string;
  /** A scheduled job's run, a settle's step. */
  readonly job: boolean;
  readonly units: number;
  readonly crossed: readonly string[];
  readonly tabled: Tabled;
}

const CHILD = "_reference/childComponent/";
const COMPONENT = `${CHILD}embedded/`;
const JOBS = "_scheduled_functions";
/** docs/spec/mutations/admission.yaml, Retired */
const RETIRING = "steps:retire";
/** Where an application's transports are, and its embedded component's modules, as the build
 * names each module's context (`src/bundler/contexts.ts`). */
const TRANSPORT = "_embedded/transport/";
/** Where Embedded's generated modules are, each keeping its context as the component's do. */
const GENERATED = "_embedded/";
const COUNTED = "_component/embedded/";

/** A function reference's name: `module:export` as Convex's `getFunctionName` spells it, and a
 * component reference (`components.embedded.fields.push`) by its module and export too. */
/** A function handle as the oracle's `createFunctionHandle` gives it: the function's name. */
const HANDLE = "function://";

const addressed = (address: object): string => {
  const handle: unknown = Reflect.get(address, "functionHandle");
  if (typeof handle === "string") return handle.slice(HANDLE.length);
  const name: unknown = Reflect.get(address, "name");
  if (typeof name === "string") return name;
  const path: unknown = Reflect.get(address, "reference");
  if (typeof path !== "string" || !path.startsWith(CHILD))
    throw new EmbeddedInvariantError(`oracle: a reference to no function (${String(path)})`);
  // Another component's function keeps its mount in its name: `auth/public:getSession`.
  const rest = path.startsWith(COMPONENT) ? path.slice(COMPONENT.length) : path.slice(CHILD.length);
  const at = rest.lastIndexOf("/");
  return `${rest.slice(0, at)}:${rest.slice(at + 1)}`;
};
// convex-js's own lookup, which reads a name twice and a path once.
const named = (reference: unknown): string => addressed(getFunctionAddress(reference));

/** A value's nesting as `ConvexValue::nesting` counts it, each array within `MAX_ARRAY_LEN` and
 * each object within `MAX_OBJECT_FIELDS` (convex-backend `value/src/array.rs`, `check_array_len`;
 * `value/src/object.rs`). */
const nesting = (value: Value): number => {
  if (Array.isArray(value)) {
    if (value.length > LIMITS.arrayItems)
      throw new ApplicationError(
        `Array length is too long (${value.length} > maximum length ${LIMITS.arrayItems})`,
      );
    return 1 + Math.max(0, ...value.map(nesting));
  }
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return 0;
  const fields = Object.keys(value).length;
  if (fields > LIMITS.objectFields)
    throw new ApplicationError(
      `Object has too many fields (${fields} > maximum number ${LIMITS.objectFields})`,
    );
  return 1 + Math.max(0, ...Object.values(value).map(nesting));
};

/** A value as it crosses a function call: Convex's JSON and back, `undefined` as `null`, within
 * `ConvexValue`'s bounds (convex-backend `value/src/size.rs`, `check_nesting`). */
const crossing = (value: unknown): { held: unknown; json: JSONValue } => {
  const json = value === undefined ? null : convexToJson(Registry.value(value));
  const held = jsonToConvex(json);
  const deep = nesting(held);
  if (deep > LIMITS.valueNesting)
    throw new ApplicationError(
      `Value is too nested (nested ${deep} levels deep > maximum nesting ${LIMITS.valueNesting})`,
    );
  return { held, json };
};
const crossed = (value: unknown): unknown => crossing(value).held;

/** A call's arguments as convex-js takes them (`common/index.ts`, `parseArgs`). */
const parsed = (args: unknown): unknown => {
  if (args === undefined) return {};
  if (typeof args === "object" && args !== null) {
    const prototype: unknown = Reflect.getPrototypeOf(args);
    if (prototype === null || prototype === Object.prototype) return args;
    if (Object(Reflect.get(Object(prototype), "constructor")).name === "Object") return args;
  }
  throw new ApplicationError(
    `The arguments to a Convex function must be an object. Received: ${Reflect.apply(String, undefined, [args])}`,
  );
};

/** What convex-backend refuses of a call before its function runs, whose words cross a nested call
 * as they are (`udf/src/validation.rs`, `JsError::from_message`). */
class Unrun extends ApplicationError {}

/** A function by its handler, and its kind but where another component's stands in for it. */
/** One application mutation a caller's request ran ({@link Registry.applied}). */
export interface Applied {
  readonly path: string;
  readonly subject: string | null;
  readonly counter: number | null;
  readonly undone: boolean;
}

interface Registered {
  readonly kind?: "Query" | "Mutation" | "Action";
  readonly run: Handler;
}

export class Registry {
  /** Where the deployment's files read and its uploads post: a host the World answers itself. */
  static readonly FILES = "https://oracle.invalid/files";
  readonly #handlers = new Map<string, Registered>();
  /** The functions whose arguments or answer their validators hold to a shape, which Convex parses
   * from its JSON on each call (convex-backend `model/src/modules/module_versions.rs`). */
  readonly shaped = new Set<string>();
  /** The jobs {@link drain} ran, by name. */
  readonly ran = new Map<string, number>();
  /** Each writer a retire step ran for while another of its writer waited: two collection passes
   * at once (docs/spec/mutations/admission.yaml, Retired). */
  readonly chains: string[] = [];
  /** The job {@link step} ran last, by name, and its `_scheduled_functions` document. */
  last: string | undefined;
  job: string | undefined;
  /** Each nested mutation's calls and the bytes of the arguments handed them, by name. */
  readonly handed = new Map<string, { calls: number; bytes: number; given?: unknown }>();
  /** The nested calls every function made so far, queries and mutations, each a function
   * execution of its own on Convex. */
  calls = 0;
  /** {@link calls} by the function called. */
  readonly called = new Map<string, number>();
  /** The application's calls of the component, by the function called: the crossings the owner's
   * one call an operation counts (11-09), never a component function's own nested calls. */
  readonly entered = new Map<string, number>();
  /** The application's runs of a record through its transport that returned, each a record's step
   * of its push (docs/spec/fields/log.yaml, Hold): their count, the bytes of their arguments and
   * answers as Convex's JSON carries them, and the documents they read and wrote. */
  readonly stepped = { calls: 0, bytes: 0, read: 0, written: 0 };
  /** The application mutations a caller's request ran through their transport, each the function
   * a record's step names or a forward calls and the subject of the identity it ran as, `null`
   * signed out: who each push's records and forwards ran as (docs/spec/runtime/kernel.yaml,
   * Gated). `counter` is its record's, `null` a forward's; `undone` where its call threw and rolled
   * back. */
  readonly applied: Applied[] = [];
  /** Whether a nested call that throws keeps its writes, as no Convex deployment does: a planted
   * fault ({@link Socket.impersonate}). */
  keeping = false;
  /** The documents each function's calls read, by the function called, those of the calls it
   * made included. */
  readonly read = new Map<string, number>();
  /** Where set, each function call's arguments and result as Convex's JSON carries them, by
   * name: what crosses between functions (`large`). */
  crossings: Map<string, { calls: number; args: number; result: number }> | undefined;
  /** Each mutation a run calls, what it was handed and what it answered, where a check reads them. */
  handing: ((called: string, given: unknown, answered: unknown) => void) | undefined;
  /** Each mutation a run called that threw to its caller, by name in the order they threw: Convex
   * keeps no context of a call that threw. */
  readonly threw: string[] = [];
  /** What the last {@link mutation} spent. */
  used: Used | undefined;
  /** Every root operation committed since {@link costs} last took them, its application's calls
   * of the component counted. */
  #ops: Op[] = [];
  /** The component calls the running root operation's application made, by function. */
  #crossed: string[] = [];
  /** The most bytes one job {@link step} ran wrote in its transaction. */
  jobRanges = 0;
  jobBytes = 0;

  readonly #components = new Set<string>();
  /** The application's functions in a module named as a component's, by name. */
  readonly #beside = new Set<string>();
  readonly #globals = new Globals();
  /** The other components installed beside the embedded one, by mount. */
  readonly #mounts = new Set<string>();
  /** The registered modules that export `experimental_reuseContext` ({@link #start}). */
  readonly #reused = new Set<string>();

  /** The deployment's clock in milliseconds from its start, which only {@link elapse} moves: a
   * job scheduled past it waits (Principle 3: a wake at the next deadline), and a token whose
   * `exp` it passes is refused. */
  #now = 0;

  /** The deployment's clock in milliseconds from its start. */
  get clock(): number {
    return this.#now;
  }

  /** The caller's identity every function run from here on reads, `null` signed out; a scheduled
   * job reads none, as Convex runs it with no auth. */
  identity: UserIdentity | null = null;
  /** The name `ctx.meta.getDeploymentMetadata()` answers, another once the address the device
   * connects to leads to another deployment (docs/spec/sync/reset.md, Foreign). */
  deployment = "oracle";
  /** How many times a run read the caller's identity (docs/spec/sync/pages.yaml, Caller). */
  observed = 0;

  /** `contexts`: the index ranges each module's reused context adds to a call, as the build counts
   * them into a pack (`src/bundler/contexts.ts`); a module it counted none for adds a call's load
   * (`callIndexRanges`). */
  constructor(
    private readonly store: Versions,
    private readonly contexts: Readonly<Record<string, number>> = {},
  ) {
    for (const [module, exports] of Object.entries({
      chunks,
      contracts,
      directory,
      fields,
      keyrings,
      protocol,
      replicas,
      rev,
      rows,
      steps,
    })) {
      this.#components.add(module);
      this.#reuse(module, exports);
      for (const [name, registration] of Object.entries(exports))
        this.add(`${module}:${name}`, registration);
    }
  }

  /** Whether `name` is a function of the component, not the application's. */
  component(name: string): boolean {
    if (this.#beside.has(name)) return false;
    return this.#components.has(name.slice(0, name.lastIndexOf(":")));
  }

  /** `doc` typed as a Convex document: the oracle's own documents are built as Convex's. */
  static document(this: void, doc: unknown): GenericDocument | null {
    const held: GenericDocument | null = Reflect.apply(
      (input: GenericDocument | null) => input,
      undefined,
      [doc],
    );
    return held;
  }

  /** A nested call as convex-js makes it: its options' properties read as it is called, where a
   * throw is its caller's own, and the rest in `body`'s promise. A query's stale option is `read`, or
   * `refused` in a query (docs/spec/runtime/meta.yaml, Stale); a mutation's is `unread`. */
  static #asking(
    this: void,
    option: "read" | "refused" | "unread",
    body: (
      reference: unknown,
      args: unknown,
      asked: Handed | undefined,
      stale: boolean,
    ) => Promise<unknown>,
  ) {
    return (
      reference: unknown,
      args?: unknown,
      options?: { useStaleSnapshot?: boolean; transactionLimits?: Handed },
    ): Promise<unknown> => {
      const stale = option !== "unread" && Boolean(options?.useStaleSnapshot);
      if (stale && option === "refused")
        throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
      return body(reference, args, options?.transactionLimits, stale);
    };
  }

  /** A file's id as convex-backend parses it (`model/src/file_storage/mod.rs`, `FileStorageId`):
   * a hosted id, or the UUID it was named by before. */
  static #stored(this: void, method: string, id: string): void {
    if (
      Refusals.undecoded(id) === undefined ||
      /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id)
    )
      return;
    throw new ApplicationError(
      `Invalid argument \`storageId\` for \`${method}\`: Invalid storage ID: "${id}". Storage ID should be an\n                    Id of '_storage' table, or a UUID string.`,
    );
  }

  /** The limits a nested call was handed, which Convex serializes as the call is made, after its
   * arguments (convex-js `runUdf`). */
  static #limits(this: void, asked: Handed | undefined): Handed | undefined {
    return asked ? { ...asked } : undefined;
  }

  /** `value` typed as a Convex value: the oracle's own values are built as Convex's. */
  static value(this: void, value: unknown): Value {
    const held: Value = Reflect.apply((input: Value) => input, undefined, [value]);
    return held;
  }

  /** The functions of a component installed at `mount`, its modules' every registered function
   * under `<mount>/<module>:<name>`, each reading and writing the component's own tables
   * ({@link Ctx.mounted}). */
  mount(mount: string, modules: Readonly<Record<string, object>>): void {
    this.#mounts.add(mount);
    for (const [module, exports] of Object.entries(modules)) {
      this.#reuse(`${mount}/${module}`, exports);
      for (const [name, registration] of Object.entries(exports))
        this.add(`${mount}/${module}:${name}`, registration);
    }
  }

  #reuse(module: string, exports: object): void {
    if (Reflect.get(exports, "experimental_reuseContext") === true) this.#reused.add(module);
  }

  /** `handler` under `name`, as a function another component mounts registers it. */
  define(name: string, handler: (args: unknown) => Promise<unknown>): void {
    this.#handlers.set(name, { run: async (_, args) => await handler(args) });
  }

  /** `registration` under `name`, where it is a registered Convex function: arguments its `args`
   * validator refuses are refused before its handler runs, as Convex refuses them. */
  add(name: string, registration: unknown): void {
    const held: unknown = Reflect.get(Object(registration), "_handler");
    const kind = (["Query", "Mutation", "Action"] as const).find(
      (each) => Reflect.get(Object(registration), `is${each}`) === true,
    );
    if (typeof held !== "function" || kind === undefined) return;
    const exported: unknown = Reflect.get(Object(registration), "exportArgs");
    const returned: unknown = Reflect.get(Object(registration), "exportReturns");
    if (typeof exported !== "function" || typeof returned !== "function")
      throw new EmbeddedInvariantError(`oracle: ${name}'s validators not exported`);
    const inside =
      this.component(name) || [...this.#mounts].some((held) => name.startsWith(`${held}/`));
    const [validator, returns] = [exported, returned].map(
      (each) =>
        new Validator(
          String(Reflect.apply(each, registration, [])),
          inside ? undefined : this.store.refusals?.owner,
        ),
    );
    if (validator?.shapeless !== true || returns?.shapeless !== true) this.shaped.add(name);
    const run: Handler = async (ctx, args) => {
      const refused = validator?.refusal(args);
      if (refused !== undefined) throw new Unrun(`ArgumentValidationError: ${refused}`);
      const answer: unknown = await Promise.resolve(Reflect.apply(held, undefined, [ctx, args]));
      const unanswered = returns?.refusal(answer);
      if (unanswered !== undefined)
        throw new ApplicationError(`ReturnsValidationError: ${unanswered}`);
      return answer;
    };
    this.#handlers.set(name, { kind, run });
  }

  /** Where the installed component `name` is a function of is mounted. */
  #mount(name: string): string | undefined {
    return [...this.#mounts].find((held) => name.startsWith(`${held}/`));
  }

  /** The application's function `name` in a module named as a component's, registered where the
   * component has no function of that name. */
  beside(name: string, registration: unknown): void {
    if (this.#handlers.has(name)) return;
    this.#beside.add(name);
    this.add(name, registration);
  }

  /** The tables `name` reads and writes: its component's, the embedded one's or the
   * application's. */
  #db(ctx: Ctx, name: string): Ctx["db"] {
    const mount = this.#mount(name);
    if (mount !== undefined) return ctx.mounted(mount);
    return this.component(name) ? ctx.db : ctx.app;
  }

  /** The function `reference` names, refused where it is no `asked`, once `loads` read its module
   * (`udf/src/validation.rs`). */
  #handler(
    reference: unknown,
    asked?: Registered["kind"],
    loads?: (name: string) => void,
  ): { name: string; run: Handler } {
    const name = named(reference);
    const held = this.#handlers.get(name);
    if (held === undefined) throw new EmbeddedInvariantError(`oracle: no function ${name}`);
    if (asked !== undefined && held.kind !== undefined && held.kind !== asked) {
      loads?.(name);
      throw new ApplicationError(
        `Trying to execute ${name.replace(":", ".js:")} as ${asked}, but it is defined as ${held.kind}.`,
      );
    }
    return { name, run: held.run };
  }

  /**
   * A function's context over `ctx`, `name` its metadata's, `job` the scheduled job it runs, which
   * the functions it runs see too: their request is the job's, as Convex's nested calls share it.
   */
  ctx(ctx: Ctx, name: string, writable: boolean, job: string | null = null): object {
    const meta: unknown = ctx.meta;
    const metrics: unknown = Reflect.get(Object(meta), "getTransactionMetrics");
    const calls = new Calls();
    const validate = (called: string): void => ctx.validate(name, called, this.#mount(called));
    // A handle is looked up by its row, a range of its own, and an installed component's function by
    // its module's exports (convex-backend `components/handles.rs`, `lookup`; `components/mod.rs`,
    // `resolve_export`).
    const resolved = (reference: unknown): string => {
      const target = named(reference);
      const handle: unknown = Reflect.get(getFunctionAddress(reference), "functionHandle");
      if (typeof handle === "string") ctx.interval(`_function_handles\0_id\0${handle}`);
      const mount = this.#mount(target);
      if (mount === undefined || this.#handlers.has(target)) return target;
      ctx.loads(name, target);
      throw new ApplicationError(
        `Child component '${mount}' does not export '${target.slice(mount.length + 1).replace(":", ".")}'`,
      );
    };
    const schedule = async (at: number, reference: unknown, args: unknown): Promise<string> => {
      if (!writable) throw new EmbeddedInvariantError("oracle: a query scheduled a function");
      const target = resolved(reference);
      ctx.scheduled(name, target);
      return await ctx.db.insert(JOBS, {
        name: target,
        args: crossed(parsed(args)),
        scheduledTime: at,
        // Convex's own `_scheduled_functions` state, spelled as Convex spells it.
        // ast-grep-ignore: no-ing-name-ts
        state: { kind: "pending" },
      });
    };
    // convex-js's `createFunctionHandle` and `log.audit` are the syscalls a function makes outside
    // `ctx` (`performAsyncSyscall`): the first reads an installed component's module, then the
    // function's handle by its path (convex-backend `components/handles.rs`, `get`), and the
    // second's line is taken.
    Reflect.set(globalThis, "Convex", {
      asyncSyscall: async (op: string, args: string): Promise<string> => {
        if (op === "1.0/auditLog") return JSON.stringify(null);
        if (op !== "1.0/createFunctionHandle")
          throw new EmbeddedInvariantError(`oracle: no syscall ${op}`);
        const target = addressed(Object(JSON.parse(args)));
        if (this.#mount(target) !== undefined) ctx.loads(name, target);
        ctx.interval(`_function_handles\0by_component_path\0${target}`);
        return JSON.stringify(`${HANDLE}${target}`);
      },
    });
    return {
      db: this.#db(ctx, name),
      meta: {
        getSnapshotTs: Reflect.get(Object(meta), "getSnapshotTs"),
        getTransactionMetrics: async (): Promise<unknown> => {
          const end = await calls.turn();
          try {
            return typeof metrics === "function"
              ? await Reflect.apply(metrics, meta, [])
              : undefined;
          } finally {
            end();
          }
        },
        getFunctionMetadata: async () => ({
          name,
          componentPath: "",
          type: writable ? "mutation" : "query",
          visibility: "public",
        }),
        getDeploymentMetadata: async () => ({ name: this.deployment, region: null, class: "s16" }),
        getRequestMetadata: async () => ({
          requestId: "oracle",
          ip: null,
          userAgent: null,
          scheduledFunctionId: job,
        }),
      },
      auth: {
        getUserIdentity: async () => {
          this.observed += 1;
          return job === null ? this.identity : null;
        },
      },
      storage: {
        getUrl: async (id: string) => {
          Refusals.given(id, 1, "storageId", "getUrl");
          Registry.#stored("storage.getUrl", id);
          return (await ctx.db.system.get("_storage", id)) === null
            ? null
            : `${Registry.FILES}/${id}`;
        },
        generateUploadUrl: async () => `${Registry.FILES}/upload`,
        delete: async (id: string) => {
          Registry.#stored("storage.delete", id);
          if ((await ctx.db.system.get("_storage", id)) === null)
            throw new ApplicationError(`storage id ${id} not found`);
          await ctx.db.delete("_storage", id);
        },
      },
      ...(writable
        ? {
            scheduler: {
              // convex-js `runAfterSyscallArgs` and `runAtSyscallArgs`: the time is refused before
              // the function is resolved and the arguments are serialized.
              runAfter: async (delay: unknown, reference: unknown, args?: unknown) => {
                if (typeof delay !== "number") throw new Error("`delayMs` must be a number");
                if (!Number.isFinite(delay)) throw new Error("`delayMs` must be a finite number");
                if (delay < 0) throw new Error("`delayMs` must be non-negative");
                return await schedule(this.#now + delay, reference, args);
              },
              runAt: async (at: unknown, reference: unknown, args?: unknown) => {
                const when = at instanceof Date ? at.valueOf() : at;
                if (typeof when !== "number")
                  throw new Error("The invoke time must a Date or a timestamp");
                return await schedule(when, reference, args);
              },
              cancel: async (id: string) => {
                const undecoded = Refusals.undecoded(id);
                if (undecoded !== undefined)
                  throw new ApplicationError(
                    `Invalid argument \`id\` for \`db.cancel_job\`: ${undecoded}`,
                  );
                ctx.interval(`${JOBS}\0_id\0${id}`);
                await ctx.db.patch(JOBS, id, { state: { kind: "canceled" } });
              },
            },
          }
        : {}),
      runQuery: Registry.#asking(
        writable ? "read" : "refused",
        async (reference, args, asked, stale) => {
          resolved(reference);
          const { name: called, run } = this.#handler(reference, "Query", validate);
          this.calls += 1;
          this.called.set(called, (this.called.get(called) ?? 0) + 1);
          const { held: given, json } = crossing(parsed(args));
          const limits = Registry.#limits(asked);
          const sized = DocumentSize.value([Registry.value(given)]);
          if (sized > LIMITS.functionArgumentBytes) throw new Error(Limit.arguments(called, sized));
          this.#crossing(name, called);
          const nested = async (): Promise<{ held: unknown; json: JSONValue }> => {
            this.#start(ctx, called);
            return await this.#within(called, async () =>
              crossing(await run(this.ctx(ctx, called, false, job), given)),
            );
          };
          // A stale query runs in a transaction of its own, which its context's reads and the call's
          // limits apply to (convex-backend `run_udf`, `clone_for_snapshot_query`;
          // docs/spec/runtime/meta.yaml, Nested, Uncharged).
          const end = await calls.turn();
          const reading = ctx.used.documentsRead;
          let answered: { held: unknown; json: JSONValue };
          try {
            validate(called);
            answered = await this.#globals.run(async () =>
              stale
                ? await this.store.read(ctx.version - this.older, async (read) => {
                    const body = async (): Promise<{ held: unknown; json: JSONValue }> => {
                      this.#start(read, called);
                      return crossing(await run(this.ctx(read, called, false, job), given));
                    };
                    return limits === undefined ? await body() : await read.bound(limits, body);
                  })
                : await ctx.journaled(async () =>
                    limits === undefined ? await nested() : await ctx.bound(limits, nested),
                  ),
            );
          } finally {
            end();
            this.#read(called, ctx.used.documentsRead - reading);
          }
          const size = DocumentSize.value(Registry.value(answered.held));
          if (size > LIMITS.functionResultBytes) throw new Error(Limit.result(called, size));
          this.#cross(stale ? `${called} (stale)` : called, json, answered.json);
          return answered.held;
        },
      ),
      runMutation: Registry.#asking("unread", async (reference, args, asked) => {
        if (!writable) throw new EmbeddedInvariantError("oracle: a query ran a mutation");
        const { name: called, run } = this.#handler(reference, "Mutation", validate);
        this.calls += 1;
        this.called.set(called, (this.called.get(called) ?? 0) + 1);
        const { held: given, json } = crossing(parsed(args));
        const limits = Registry.#limits(asked);
        const sized = DocumentSize.value([Registry.value(given)]);
        if (sized > LIMITS.functionArgumentBytes) throw new Error(Limit.arguments(called, sized));
        const handed = this.handed.get(called) ?? { calls: 0, bytes: 0 };
        const bytes = JSON.stringify(json).length;
        handed.calls += 1;
        handed.bytes += bytes;
        handed.given = given;
        this.handed.set(called, handed);
        let restore: (() => void) | undefined;
        const logged = (filed: number | undefined, undone: boolean): void => {
          if (job !== null || !called.startsWith(`${Transport.MODULE}/`)) return;
          const subject = this.identity?.subject ?? null;
          for (const ran of Registry.#named(called, given).slice(0, filed))
            this.applied.push({ ...ran, subject, undone });
        };
        this.#crossing(name, called);
        const nested = async (): Promise<{ held: unknown; json: JSONValue }> => {
          this.#start(ctx, called);
          return await this.#within(called, async () =>
            crossing(await run(this.ctx(ctx, called, true, job), given)),
          );
        };
        const end = await calls.turn();
        const reading = ctx.used.documentsRead;
        const writing = ctx.used.documentsWritten;
        try {
          validate(called);
          const { held: answered, json: answer } = await this.#globals.run(async () => {
            restore = ctx.mark();
            const ran = limits === undefined ? await nested() : await ctx.bound(limits, nested);
            this.handing?.(called, given, ran.held);
            const size = DocumentSize.value([Registry.value(ran.held)]);
            if (size > LIMITS.functionResultBytes) throw new Error(Limit.result(called, size));
            return ran;
          });
          this.#cross(called, json, answer);
          logged(
            called.endsWith(`:${Transport.RUN}`)
              ? routedAnswerCrossing.decode(answered).filed
              : undefined,
            false,
          );
          if (called.startsWith(`${Transport.MODULE}/`) && called.endsWith(`:${Transport.RUN}`)) {
            this.stepped.calls += 1;
            this.stepped.bytes += bytes + JSON.stringify(answer).length;
            this.stepped.read += ctx.used.documentsRead - reading;
            this.stepped.written += ctx.used.documentsWritten - writing;
          }
          return answered;
        } catch (error) {
          if (!this.keeping) restore?.();
          logged(undefined, !this.keeping);
          this.threw.push(called);
          throw error;
        } finally {
          end();
          this.#read(called, ctx.used.documentsRead - reading);
        }
      }),
    };
  }

  /** The function and counter of each record the transport call `called` of `given` carries, in
   * order, or the function a forward calls. */
  static #named(
    this: void,
    called: string,
    given: unknown,
  ): { path: string; counter: number | null }[] {
    if (!called.endsWith(`:${Transport.RUN}`))
      return [{ path: new Transport(called).target, counter: null }];
    const { records } = routedCrossing.decode(Reflect.get(Object(given), Transport.FIELD));
    return records.map(({ pushed }) => ({ path: pushed.functionName, counter: pushed.counter }));
  }

  /** A nested query's or mutation's throw as its caller catches it: convex-backend formats the thrown value
   * (`format_uncaught_error`, or V8's message of a value no `Error` is) and convex-js rethrows a
   * `ConvexError` of that message and its data, or an `Error` of it (`performAsyncSyscall`). */
  static failed(this: void, error: unknown): Error {
    if (error instanceof Unrun) return new ApplicationError(error.message);
    const { name, message, data } = Registry.#thrown(error);
    const formatted =
      name !== "" && message.startsWith(`Uncaught ${name}: `)
        ? message
        : `Uncaught${name === "" ? "" : ` ${name}`}${name !== "" && message !== "" ? ":" : ""}${message === "" ? "" : ` ${message}`}`;
    if (data === undefined) return new ApplicationError(formatted);
    const rethrown = new ConvexError(data);
    rethrown.message = formatted;
    return rethrown;
  }

  /** convex-js serializes a thrown `ConvexError`'s data (`serializeConvexErrorData`), its own throw
   * thrown instead; convex-backend reads an `Error`'s name, message, stack and data
   * (`extract_source_mapped_error`), and otherwise formats V8's message of the value
   * (`format_traceback`). */
  static #thrown(this: void, error: unknown): { name: string; message: string; data?: Value } {
    let thrown: unknown;
    try {
      thrown = serialized(error);
    } catch (inner) {
      thrown = inner;
    }
    const read = extracted(thrown);
    if (read === undefined) return { name: "", message: thrownText(thrown) };
    const { name, message, data } = read;
    return { name, message, ...(data === undefined ? {} : { data: Registry.value(data) }) };
  }

  #read(name: string, documents: number): void {
    this.read.set(name, (this.read.get(name) ?? 0) + documents);
  }

  /** Where set, the function whose every nested call loses its caller's transaction, as one
   * crossing a limit as its module loads does ({@link Ctx.load}). */
  losing: string | undefined;

  /** How many versions behind its caller's a stale read runs (docs/spec/runtime/meta.yaml, Stale). */
  older = 0;

  /** A nested call of `name` starting in `ctx`'s transaction: its module's context, at every call,
   * inside the limits it was handed, which Convex sets before the call's context runs
   * (convex-backend `run_udf`, `set_transaction_limits`, then `execute_nested_udf`), where its
   * module keeps one; a module that keeps none applies no reads at a call, as the pinned backend
   * answers a repeat or sibling call of one. */
  #start(ctx: Ctx, name: string): void {
    if (name === this.losing) {
      this.store.lost = Versions.LOST;
      throw new Error(Limit.text("databaseQueries"));
    }
    const module = name.slice(0, name.lastIndexOf(":"));
    if (!this.#reused.has(module) && !module.startsWith(GENERATED)) return;
    const counted = this.#components.has(module)
      ? `${COUNTED}${module}`
      : module.startsWith(TRANSPORT)
        ? module.slice(TRANSPORT.length)
        : module;
    ctx.load(this.contexts[counted] ?? LIMITS.callIndexRanges);
  }

  #cross(name: string, args: JSONValue, result: JSONValue): void {
    const crossings = this.crossings;
    if (crossings === undefined) return;
    const held = crossings.get(name) ?? { calls: 0, args: 0, result: 0 };
    held.calls += 1;
    held.args += JSON.stringify(args).length;
    held.result += JSON.stringify(result).length;
    crossings.set(name, held);
  }

  /** The mutation `name` run on its own, committed unless it throws: its transaction starts with
   * the context of its module where the build counted the function's own, the push endpoint's, as
   * Convex adds a root function's module reads to its transaction (docs/spec/runtime/limits/transactions.yaml,
   * Replay). */
  async mutation(name: string, args: unknown, at?: number): Promise<unknown> {
    const { run } = this.#handler(Registry.reference(name));
    const given = crossed(args);
    const sized = DocumentSize.value([Registry.value(given)]);
    if (sized > LIMITS.functionArgumentBytes) throw new Error(Limit.arguments(name, sized));
    this.store.op = name;
    const answered = await this.store.write(async (ctx) => {
      this.#crossed = [];
      ctx.load(this.contexts[name] ?? 0);
      const answered = await this.#within(name, async () =>
        Globals.root(async () => crossed(await run(this.ctx(ctx, name, true), crossed(given)))),
      );
      this.used = { ...ctx.used };
      return answered;
    }, at);
    this.#took(name, false);
    return answered;
  }

  /** A component function `called` from `caller`: a crossing where the application calls it. */
  #crossing(caller: string, called: string): void {
    if (!this.component(called) || this.component(caller)) return;
    this.#crossed.push(called);
    this.entered.set(called, (this.entered.get(called) ?? 0) + 1);
  }

  async #within<T>(name: string, body: () => Promise<T>): Promise<T> {
    this.store.calling.push(name);
    try {
      return await body();
    } finally {
      this.store.calling.pop();
    }
  }

  #took(name: string, job: boolean, units = 0): void {
    this.#ops.push({
      name,
      job,
      units,
      crossed: this.#crossed,
      tabled: this.store.tabled,
    });
    this.#crossed = [];
  }

  /** The root operations committed since the last look, oldest first. */
  costs(): Op[] {
    const ops = this.#ops;
    this.#ops = [];
    return ops;
  }

  /** The query `name` at the newest version, run for `subscribed` with its journal where a
   * subscription runs it. */
  async query(
    name: string,
    args: unknown,
    subscribed?: { journal?: string | undefined },
  ): Promise<unknown> {
    const { run } = this.#handler(Registry.reference(name));
    return await this.store.read(
      this.store.now,
      async (ctx) =>
        Globals.root(async () => crossed(await run(this.ctx(ctx, name, false), crossed(args)))),
      subscribed,
    );
  }

  /** The action `name` run as Convex runs one, outside any transaction: each query or mutation it
   * runs is a root call of its own. */
  async action(name: string, args: unknown): Promise<unknown> {
    const { run } = this.#handler(Registry.reference(name), "Action");
    const ctx = {
      runQuery: async (reference: unknown, given: unknown) =>
        await this.query(named(reference), given ?? {}),
      runMutation: async (reference: unknown, given: unknown) =>
        await this.mutation(named(reference), given ?? {}),
    };
    return crossed(await run(ctx, crossed(args)));
  }

  static reference(this: void, name: string): object {
    return { [Symbol.for("functionName")]: name };
  }

  /** Every pending job run, each in a mutation of its own, in the order its time and then its
   * scheduling put it, until none is left; a job that throws is marked failed and named. At most
   * `most` runs: past them the jobs never went idle. */
  async drain(most: number): Promise<{ runs: number; failed: string[] }> {
    const failed: string[] = [];
    for (let runs = 0; ; runs += 1) {
      if (this.#next() === undefined) return { runs, failed };
      if (runs >= most)
        throw new EmbeddedInvariantError(
          `oracle: the scheduled jobs never went idle (${most} runs, next ${String(this.#next()?.name)})`,
        );
      const ran = await this.step();
      if (ran !== undefined) failed.push(ran);
    }
  }

  /** The next pending job run in a mutation of its own, as {@link drain} runs each: what failed
   * of it, if it threw. */
  async step(at?: number): Promise<string | undefined> {
    const next = this.#next();
    if (next === undefined) return undefined;
    const snapshot = at !== undefined && this.store.held(at, JOBS, next._id) ? at : undefined;
    const name = String(next.name);
    const { run } = this.#handler(Registry.reference(name));
    const marker: unknown = Reflect.get(Object(next.args), "marker");
    const from = this.#passed(marker);
    const writer: unknown = Reflect.get(Object(next.args), "writer");
    if (name === RETIRING && this.#retiring(writer).some(({ _id }) => _id !== next._id))
      this.chains.push(String(writer));
    this.ran.set(name, (this.ran.get(name) ?? 0) + 1);
    this.last = name;
    this.job = next._id;
    try {
      this.store.op = name;
      await this.store.write(async (ctx) => {
        this.#crossed = [];
        await ctx.db.patch(JOBS, next._id, { state: { kind: "inProgress" } });
        await this.#within(name, async () =>
          Globals.root(async () => run(this.ctx(ctx, name, true, next._id), crossed(next.args))),
        );
        await ctx.db.patch(JOBS, next._id, { state: { kind: "success" } });
        this.jobBytes = Math.max(this.jobBytes, ctx.used.bytesWritten);
        this.jobRanges = Math.max(this.jobRanges, ctx.used.databaseQueries);
      }, snapshot);
      this.#took(
        name,
        true,
        from === undefined
          ? this.#retired(next.args)
          : (this.#passed(marker)?.row ?? from.rows) - from.row,
      );
      return undefined;
    } catch (error) {
      await this.store.write(async (ctx) => {
        await ctx.db.patch(JOBS, next._id, { state: { kind: "failed" } });
      });
      return `${name}: ${error instanceof Error ? error.message : JSON.stringify(error)}`;
    }
  }

  /** Whether a job is pending and due. */
  get pending(): boolean {
    return this.#next() !== undefined;
  }

  /** The clock moved `by` milliseconds, as wall time passes while no client calls, else to the next
   * pending job's time, as the deployment's scheduler wakes at it: whether it moved. */
  elapse(by?: number): boolean {
    if (by !== undefined) {
      this.#now += by;
      return true;
    }
    let next: number | undefined;
    for (const job of this.store.docs(JOBS)) {
      const at = Number(job.scheduledTime);
      if (Reflect.get(Object(job.state), "kind") === "pending" && at > this.#now)
        next = Math.min(next ?? at, at);
    }
    if (next === undefined) return false;
    this.#now = next;
    return true;
  }

  /** Where the pass `marker` names resumes, and its rows: none for another job, nor once its last
   * step deleted it (docs/spec/fields/log.yaml, Hold, Collected). */
  #passed(marker: unknown): { row: number; rows: number } | undefined {
    const work: unknown = this.store.docs("passes").find(({ _id }) => _id === marker)?.work;
    const rows: unknown = Reflect.get(Object(work), "rows");
    if (!Array.isArray(rows)) return undefined;
    const row: unknown = Reflect.get(Object(Reflect.get(Object(work), "resume")), "row");
    return { row: typeof row === "number" ? row : 0, rows: rows.length };
  }

  /** The counters a retire step `args` names passed: up to where the step it scheduled resumes,
   * else its writer's whole acknowledgement; none for another job
   * (docs/spec/mutations/admission.yaml, Retired). */
  #retired(args: unknown): number {
    const writer: unknown = Reflect.get(Object(args), "writer");
    const after: unknown = Reflect.get(Object(args), "after");
    if (typeof writer !== "string" || typeof after !== "number") return 0;
    const resumed: unknown = Reflect.get(Object(this.#retiring(writer)[0]?.args), "after");
    const acked: unknown = this.store
      .docs("admissions")
      .find((row) => row.writer === writer)?.acked;
    return (
      (typeof resumed === "number" ? resumed : typeof acked === "number" ? acked : after) - after
    );
  }

  /** The retire steps of `writer` pending. */
  #retiring(writer: unknown): Doc[] {
    return this.store
      .docs(JOBS)
      .filter(
        ({ name, args, state }) =>
          name === RETIRING &&
          Reflect.get(Object(state), "kind") === "pending" &&
          Reflect.get(Object(args), "writer") === writer,
      );
  }

  #next(): Doc | undefined {
    let next: Doc | undefined;
    for (const job of this.store.docs(JOBS)) {
      if (Reflect.get(Object(job.state), "kind") !== "pending") continue;
      if (Number(job.scheduledTime) > this.#now) continue;
      if (
        next === undefined ||
        Number(job.scheduledTime) < Number(next.scheduledTime) ||
        (Number(job.scheduledTime) === Number(next.scheduledTime) &&
          job._creationTime < next._creationTime)
      )
        next = job;
    }
    return next;
  }
}
