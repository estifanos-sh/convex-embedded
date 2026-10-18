/** What kind of function a registration is, as Convex names it. */
export type Kind = "query" | "mutation" | "action";

/** One function the pack registers: its kind, whether it is internal, and its handler. */
export class Registered {
  constructor(
    readonly kind: Kind,
    readonly internal: boolean,
    readonly handler: (ctx: unknown, args: unknown) => unknown,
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
      const visibility: unknown = Reflect.get(value, "visibility");
      return new Registered(kind, visibility === "internal", (ctx, args) =>
        Reflect.apply(handler, undefined, [ctx, args]),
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
    return new Registered(kind, Reflect.get(value, "isInternal") === true, (ctx, args) =>
      Reflect.apply(handler, undefined, [ctx, args]),
    );
  }

  private static kind(value: unknown): Kind | undefined {
    return value === "query" || value === "mutation" || value === "action" ? value : undefined;
  }
}

/** The pack's functions by Convex path: `module:export`, a default export at `module`. */
export class Registry {
  private readonly functions = new Map<string, Registered>();

  constructor(modules: Record<string, Record<string, unknown>>) {
    for (const [module, exports] of Object.entries(modules)) {
      for (const [name, value] of Object.entries(exports)) {
        const registered = Registered.decode(value);
        if (registered === undefined) continue;
        this.functions.set(name === "default" ? module : `${module}:${name}`, registered);
      }
    }
  }

  /** The function at `path`; `module:default` names a default export as `module` does. */
  resolve(path: string): Registered {
    const name = path.endsWith(":default") ? path.slice(0, -":default".length) : path;
    const found = this.functions.get(name);
    if (found === undefined) {
      throw new Error(
        `Could not find public function for '${name}'. Did you forget to run \`npx convex dev\` or \`npx convex deploy\`?`,
      );
    }
    return found;
  }
}
