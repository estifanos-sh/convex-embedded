import type { ValidatorJSON } from "convex/values";

import { encodeFields, encodeValidator } from "../schema/meta";
import type { Guarded, Viewed } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Load } from "../../../../docs/spec/runtime/meta.yaml";
import type { Lazy } from "../../../../docs/spec/runtime/modules.yaml";
import type { Recorded } from "../../../../docs/spec/runtime/shim.yaml";
import type { Call } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Recorded} */
export type Kind = "query" | "mutation" | "action";

/** {@link Recorded} */
export interface Hosted {
  functions: Record<string, Kind>;
  contexts: Record<string, number>;
}

/** {@link Recorded} */
const COMPONENT = "_component/embedded/";
/** {@link Load} */
const APPLICATION = "_application/";
/** {@link Recorded} {@link Viewed} */
const SETTLE = "_settle";
/** {@link Recorded} */
const KEYRINGS = "_embedded/keyrings";

/** {@link Recorded} */
export type Placement = "replicated" | "local";

/** {@link Recorded} */
export class Registered {
  constructor(
    readonly kind: Kind,
    readonly internal: boolean,
    readonly handler: (ctx: unknown, args: unknown) => unknown,
    readonly placement: Placement,
    private readonly value: object,
  ) {}

  /** {@link Recorded} */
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

  /** {@link Recorded} */
  get args(): string | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportArgs"))
      : Registered.validators(Reflect.get(this.value, "args"), true);
  }

  /** {@link Recorded} */
  get declared(): Record<string, string> | null {
    const declared: unknown = Reflect.get(this.value, "__embeddedDeclared");
    if (typeof declared !== "object" || declared === null) return null;
    const out: Record<string, string> = {};
    for (const [name, kind] of Object.entries(declared))
      if (typeof kind === "string") out[name] = kind;
    return Object.keys(out).length === 0 ? null : out;
  }

  /** {@link Recorded} {@link Call} */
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

  /** {@link Recorded} */
  get returns(): string | null {
    return typeof this.value === "function"
      ? Registered.exported(Reflect.get(this.value, "exportReturns"))
      : Registered.validators(Reflect.get(this.value, "returns"), false);
  }

  private static kind(value: unknown): Kind | undefined {
    return value === "query" || value === "mutation" || value === "action" ? value : undefined;
  }

  /** {@link Recorded} */
  private static validators(declared: unknown, args: boolean): string | null {
    if (typeof declared !== "object" || declared === null) return null;
    const isValidator = typeof Reflect.get(declared, "kind") === "string";
    if (isValidator)
      return JSON.stringify(encodeValidator(declared as Parameters<typeof encodeValidator>[0]));
    if (!args) return null;
    const fields = encodeFields(declared as Parameters<typeof encodeFields>[0]);
    return JSON.stringify({ type: "object", value: fields } satisfies ValidatorJSON);
  }

  /** {@link Recorded} */
  private static exported(read: unknown): string | null {
    if (typeof read !== "function") return null;
    const text: unknown = Reflect.apply(read, undefined, []);
    return typeof text === "string" ? text : null;
  }
}

/** {@link Recorded} */
type Loader = (file: string) => Record<string, unknown>;

/** {@link Recorded} */
export type Described = Record<string, unknown>;

/** {@link Recorded} {@link Lazy} */
export class Registry {
  private readonly functions = new Map<string, Registered>();
  /** {@link Recorded} */
  private readonly unloaded: Map<string, string>;
  /** {@link Recorded} {@link Guarded} */
  private readonly contexts: Readonly<Record<string, number>>;

  constructor(
    files: Record<string, string>,
    private readonly loader: Loader,
    evaluated: Record<string, Record<string, unknown>>,
    private readonly hosted: Hosted = { functions: {}, contexts: {} },
  ) {
    this.unloaded = new Map(Object.entries(files));
    this.contexts = {
      ...hosted.contexts,
      ...Object.fromEntries(Object.keys(evaluated).map((module) => [module, 0])),
    };
    for (const [module, exports] of Object.entries(evaluated)) this.register(module, exports);
  }

  /** {@link Recorded} {@link Guarded} {@link Viewed} */
  describe(): Described[] {
    for (const module of this.unloaded.keys()) this.load(module);
    return [
      ...[...this.functions].map(([name, registered]) => ({
        ...this.#counted(name.split(":")[0] ?? name),
        name,
        kind: registered.kind,
        internal: registered.internal,
        placement: registered.placement,
        args: registered.args,
        returns: registered.returns,
        declared: registered.declared,
        sealed: registered.sealed,
      })),
      ...Object.entries(this.hosted.functions).map(([name, kind]) => ({
        name,
        kind,
        placement: "hosted",
      })),
      ...Object.entries(this.hosted.contexts)
        .filter(
          ([module]) =>
            module.startsWith(COMPONENT) ||
            module.includes(":") ||
            module === SETTLE ||
            module === KEYRINGS,
        )
        .map(([name, context]) => ({ name, kind: "context", context })),
    ];
  }

  /** {@link Guarded} {@link Load} */
  #counted(module: string): Described {
    const context = this.contexts[module];
    return { context, load: this.contexts[`${APPLICATION}${module}`] ?? context };
  }

  /** {@link Recorded} {@link Lazy} */
  resolve(path: string): Registered {
    const name = path.endsWith(":default") ? path.slice(0, -":default".length) : path;
    const colon = name.indexOf(":");
    this.load(colon === -1 ? name : name.slice(0, colon));
    return this.found(name);
  }

  /** {@link Recorded} {@link Lazy} */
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
