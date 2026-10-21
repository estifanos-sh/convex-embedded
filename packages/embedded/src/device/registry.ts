import type { ValidatorJSON } from "convex/values";

import { fieldsJson, validatorJson } from "../schema/meta";

/** What kind of function a registration is, as Convex names it. */
export type Kind = "query" | "mutation" | "action";

/** Where a function runs: on the device and the deployment, or on the device alone. */
export type Placement = "replicated" | "local";

/**
 * One function the pack registers: its kind, where it runs, and its handler. Its validators are
 * read only when the pack compiler describes the pack (`describe`); a device reads that record
 * from the pack and never asks for them.
 */
export class Registered {
  constructor(
    readonly kind: Kind,
    readonly internal: boolean,
    readonly handler: (ctx: unknown, args: unknown) => unknown,
    readonly placement: Placement,
    private readonly value: object,
  ) {}

  /**
   * The registration `value` is: Convex's (the handler function carrying `isQuery`,
   * `isMutation` or `isAction` and its handler as own properties, `__embeddedHandler` for a
   * replicated one), or a device-only function's (`{ kind, handler, visibility }`).
   */
  static decode(this: void, value: unknown): Registered | undefined {
    if (typeof value === "object" && value !== null) {
      const kind = Registered.kind(Reflect.get(value, "kind"));
      const handler: unknown = Reflect.get(value, "handler");
      if (kind === undefined || typeof handler !== "function") return undefined;
      return new Registered(
        kind,
        Reflect.get(value, "visibility") === "internal",
        (ctx, given) => Reflect.apply(handler, undefined, [ctx, given]),
        Reflect.get(value, "placement") === "local" ? "local" : "replicated",
        value,
      );
    }
    if (typeof value !== "function") return undefined;
    const handler: unknown =
      Reflect.get(value, "__embeddedHandler") ?? Reflect.get(value, "_handler");
    if (typeof handler !== "function") return undefined;
    const kind =
      Reflect.get(value, "isQuery") === true
        ? "query"
        : Reflect.get(value, "isMutation") === true
          ? "mutation"
          : Reflect.get(value, "isAction") === true
            ? "action"
            : undefined;
    if (kind === undefined) return undefined;
    return new Registered(
      kind,
      Reflect.get(value, "isInternal") === true,
      (ctx, args) => Reflect.apply(handler, undefined, [ctx, args]),
      Reflect.get(value, "__embeddedPlacement") === "local" ? "local" : "replicated",
      value,
    );
  }

  /** The declared arguments' validator as the JSON Convex's own `exportArgs` prints. */
  get args(): ValidatorJSON | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportArgs"))
      : Registered.validators(Reflect.get(this.value, "args"), true);
  }

  /** The declared return value's validator, as `exportReturns` prints it. */
  get returns(): ValidatorJSON | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportReturns"))
      : Registered.validators(Reflect.get(this.value, "returns"), false);
  }

  private static kind(value: unknown): Kind | undefined {
    return value === "query" || value === "mutation" || value === "action" ? value : undefined;
  }

  /** A device-only function's declared validators as the JSON Convex's own `exportArgs` prints. */
  private static validators(declared: unknown, args: boolean): ValidatorJSON | null {
    if (typeof declared !== "object" || declared === null) return null;
    const isValidator = typeof Reflect.get(declared, "kind") === "string";
    if (isValidator) return validatorJson(declared as Parameters<typeof validatorJson>[0]);
    if (!args) return null;
    return { type: "object", value: fieldsJson(declared as Parameters<typeof fieldsJson>[0]) };
  }

  /** The JSON text of a registration's `exportArgs()` or `exportReturns()`, parsed. */
  private static exported(read: unknown): ValidatorJSON | null {
    if (typeof read !== "function") return null;
    const text: unknown = Reflect.apply(read, undefined, []);
    return typeof text === "string" ? (JSON.parse(text) as ValidatorJSON | null) : null;
  }
}

/**
 * A module's evaluation, by the pack module that holds it: its exports, or the promise of the
 * evaluation of a module whose top level awaits (`__native.module.evaluate`).
 */
type Loader = (file: string) => Record<string, unknown> | Promise<unknown>;

/** What the pack compiler records of one function. */
export type Described = Record<string, unknown>;

/**
 * The pack's functions by Convex path: `module:export`, a default export at `module`. A module
 * evaluates at the first call that names one of its functions, as Convex loads only the called
 * function's module (`docs/laws/engine.md`, "Modules").
 */
export class Registry {
  private readonly functions = new Map<string, Registered>();
  /** Each module not evaluated yet, by its Convex module id: the pack module that holds it. */
  private readonly unloaded: Map<string, string>;

  constructor(
    files: Record<string, string>,
    private readonly loader: Loader,
    evaluated: Record<string, Record<string, unknown>>,
  ) {
    this.unloaded = new Map(Object.entries(files));
    for (const [module, exports] of Object.entries(evaluated)) this.register(module, exports);
  }

  /**
   * Every function of the pack as the pack compiler records it: its path, kind, visibility,
   * placement, validators. It evaluates every module, which only the pack compiler asks.
   */
  describe(): Described[] | Promise<Described[]> {
    const waiting: Array<Promise<void>> = [];
    for (const module of this.unloaded.keys()) {
      const loading = this.load(module);
      if (loading !== undefined) waiting.push(loading);
    }
    if (waiting.length > 0) return Promise.all(waiting).then(() => this.describe());
    return [...this.functions].map(([name, registered]) => ({
      name,
      kind: registered.kind,
      internal: registered.internal,
      placement: registered.placement,
      args: registered.args,
      returns: registered.returns,
    }));
  }

  /**
   * The function at `path`, its module evaluated first if no call reached it yet;
   * `module:default` names a default export as `module` does.
   */
  resolve(path: string): Registered | Promise<Registered> {
    const name = path.endsWith(":default") ? path.slice(0, -":default".length) : path;
    const colon = name.indexOf(":");
    const loading = this.load(colon === -1 ? name : name.slice(0, colon));
    return loading === undefined ? this.found(name) : loading.then(() => this.found(name));
  }

  /** Evaluates `module` unless it has been: the promise of a top level that awaits, if any. */
  private load(module: string): Promise<void> | undefined {
    const file = this.unloaded.get(module);
    if (file === undefined) return undefined;
    const loaded = this.loader(file);
    if (loaded instanceof Promise) return loaded.then(() => this.load(module));
    this.unloaded.delete(module);
    this.register(module, loaded);
    return undefined;
  }

  private register(module: string, exports: Record<string, unknown>): void {
    for (const [name, value] of Object.entries(exports)) {
      const registered = Registered.decode(value);
      if (registered === undefined) continue;
      this.functions.set(name === "default" ? module : `${module}:${name}`, registered);
    }
  }

  private found(name: string): Registered {
    const found = this.functions.get(name);
    if (found === undefined) {
      throw new Error(
        `Could not find public function for '${name}'. Did you forget to run \`npx convex dev\` or \`npx convex deploy\`?`,
      );
    }
    return found;
  }
}
