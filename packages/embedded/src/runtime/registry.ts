import type { ValidatorJSON } from "convex/values";

import { encodeFields, encodeValidator } from "../schema/meta";
import type { Guarded, Viewed } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Lazy } from "../../../../docs/spec/runtime/modules.yaml";

/** What kind of function a registration is, as Convex names it. */
export type Kind = "query" | "mutation" | "action";

/**
 * What the deployment holds that the pack names and never holds: its functions and tables, and
 * the index ranges each module's reused context adds to a call, by the Convex module id a device
 * names the call by.
 */
export interface Hosted {
  functions: Record<string, Kind>;
  tables: string[];
  contexts: Record<string, number>;
}

/** The module id prefix of the embedded component's functions. */
const COMPONENT = "_component/embedded/";
/** The push's settle module, whose held fields' check a device predicts ({@link Viewed}). */
const SETTLE = "_settle";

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

  /**
   * The declared arguments' validator as the JSON text Convex's own `exportArgs` prints, which the
   * pack carries as text, as a deployment does: a value would cap how deep it nests.
   */
  get args(): string | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportArgs"))
      : Registered.validators(Reflect.get(this.value, "args"), true);
  }

  /** Each argument a replicated mutation declared a collaborative whole value, by its merge kind:
   * the arguments a device diffs its held fields against. */
  get declared(): Record<string, string> | null {
    const declared: unknown = Reflect.get(this.value, "__embeddedDeclared");
    if (typeof declared !== "object" || declared === null) return null;
    const out: Record<string, string> = {};
    for (const [name, kind] of Object.entries(declared))
      if (typeof kind === "string") out[name] = kind;
    return Object.keys(out).length === 0 ? null : out;
  }

  /** Each argument a replicated mutation declared sealed: its audience argument, and the table
   * field its validator sits at (docs/spec/fields/sealed.yaml, Call). */
  get sealed(): Record<string, Record<string, string>> | null {
    const sealed: unknown = Reflect.get(this.value, "__embeddedSealed");
    if (typeof sealed !== "object" || sealed === null) return null;
    const out: Record<string, Record<string, string>> = {};
    for (const [name, described] of Object.entries(sealed)) {
      if (typeof described !== "object" || described === null) continue;
      const fields: Record<string, string> = {};
      for (const [key, value] of Object.entries(described))
        if (typeof value === "string") fields[key] = value;
      out[name] = fields;
    }
    return Object.keys(out).length === 0 ? null : out;
  }

  /** The declared return value's validator, as the text `exportReturns` prints. */
  get returns(): string | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportReturns"))
      : Registered.validators(Reflect.get(this.value, "returns"), false);
  }

  private static kind(value: unknown): Kind | undefined {
    return value === "query" || value === "mutation" || value === "action" ? value : undefined;
  }

  /** A device-only function's declared validators as the text Convex's own `exportArgs` prints. */
  private static validators(declared: unknown, args: boolean): string | null {
    if (typeof declared !== "object" || declared === null) return null;
    const isValidator = typeof Reflect.get(declared, "kind") === "string";
    if (isValidator)
      return JSON.stringify(encodeValidator(declared as Parameters<typeof encodeValidator>[0]));
    if (!args) return null;
    const fields = encodeFields(declared as Parameters<typeof encodeFields>[0]);
    return JSON.stringify({ type: "object", value: fields } satisfies ValidatorJSON);
  }

  /** The text of a registration's `exportArgs()` or `exportReturns()`. */
  private static exported(read: unknown): string | null {
    if (typeof read !== "function") return null;
    const text: unknown = Reflect.apply(read, undefined, []);
    return typeof text === "string" ? text : null;
  }
}

/** A module's evaluation, by the pack module that holds it: its exports (`__native.module.evaluate`). */
type Loader = (file: string) => Record<string, unknown>;

/** What the pack compiler records of one function. */
export type Described = Record<string, unknown>;

/**
 * The pack's functions by Convex path: `module:export`, a default export at `module`. A module
 * evaluates at the first call that names one of its functions, as Convex loads only the called
 * function's module ({@link Lazy}).
 */
export class Registry {
  private readonly functions = new Map<string, Registered>();
  /** Each module not evaluated yet, by its Convex module id: the pack module that holds it. */
  private readonly unloaded: Map<string, string>;
  /**
   * {@link Guarded}: the index ranges each module's reused context adds to a call, by its Convex
   * module id: a deployment module's as the build counted it, and none for the runtime's own
   * (`evaluated`), which no deployment holds, so a record naming one is refused there before any
   * module loads.
   */
  private readonly contexts: Readonly<Record<string, number>>;

  constructor(
    files: Record<string, string>,
    private readonly loader: Loader,
    evaluated: Record<string, Record<string, unknown>>,
    private readonly hosted: Hosted = { functions: {}, tables: [], contexts: {} },
  ) {
    this.unloaded = new Map(Object.entries(files));
    this.contexts = {
      ...hosted.contexts,
      ...Object.fromEntries(Object.keys(evaluated).map((module) => [module, 0])),
    };
    for (const [module, exports] of Object.entries(evaluated)) this.register(module, exports);
  }

  /**
   * Every function of the pack as the pack compiler records it: its path, kind, visibility,
   * placement, validators; then each of the deployment's own functions the pack names but never
   * runs, by path and kind, which a replicated mutation may schedule, each of its tables, kind
   * `table`, and each module of the embedded component, kind `context`, with its counted context,
   * which a device predicts the deployment's own calls of ({@link Guarded}), the push
   * endpoint's, by its name, which starts every replay's transaction, and the push's settle
   * module's, whose `checking` a held field's check calls ({@link Viewed}). It evaluates every module, which only the pack compiler asks.
   */
  describe(): Described[] {
    for (const module of this.unloaded.keys()) this.load(module);
    return [
      ...[...this.functions].map(([name, registered]) => ({
        name,
        kind: registered.kind,
        internal: registered.internal,
        placement: registered.placement,
        args: registered.args,
        returns: registered.returns,
        declared: registered.declared,
        sealed: registered.sealed,
        context: this.contexts[name.split(":")[0] ?? name],
      })),
      ...Object.entries(this.hosted.functions).map(([name, kind]) => ({
        name,
        kind,
        placement: "hosted",
      })),
      ...this.hosted.tables.map((name) => ({ name, kind: "table", placement: "hosted" })),
      ...Object.entries(this.hosted.contexts)
        .filter(
          ([module]) => module.startsWith(COMPONENT) || module.includes(":") || module === SETTLE,
        )
        .map(([name, context]) => ({ name, kind: "context", context })),
    ];
  }

  /**
   * The function at `path`, its module evaluated first if no call reached it yet;
   * `module:default` names a default export as `module` does.
   */
  resolve(path: string): Registered {
    const name = path.endsWith(":default") ? path.slice(0, -":default".length) : path;
    const colon = name.indexOf(":");
    this.load(colon === -1 ? name : name.slice(0, colon));
    return this.found(name);
  }

  /** Evaluates `module` unless it has been. */
  private load(module: string): void {
    const file = this.unloaded.get(module);
    if (file === undefined) return;
    const loaded = this.loader(file);
    this.unloaded.delete(module);
    this.register(module, loaded);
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
      throw new Error(`Could not find public function for '${name}'.`);
    }
    return found;
  }
}
