import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Loads } from "./loads";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

type Meta = { getFunctionMetadata(): Promise<{ name: string }> };

/** {@link Guarded}, {@link Nested} */
export class Loaded {
  static readonly #KEY = Symbol("embeddedLoaded");

  constructor(
    private readonly meta: Meta,
    private state:
      | { kind: "unstarted" }
      | { kind: "handed"; readonly modules: readonly string[] }
      | { kind: "loaded"; readonly modules: Set<string> },
  ) {}

  /** {@link Guarded} */
  static decode(this: void, ctx: object): Loaded | undefined {
    const held: unknown = Reflect.get(ctx, Loaded.#KEY);
    return held instanceof Loaded ? held : undefined;
  }

  on<Ctx extends object>(ctx: Ctx): Ctx {
    return Object.assign(ctx, { [Loaded.#KEY]: this });
  }

  async held(loads: Loads, reference: unknown): Promise<Partial<Usage>> {
    const context = loads.of(reference).databaseQueries ?? LIMITS.callIndexRanges;
    const shared = this.state.kind === "unstarted" ? Loads.SHARED : 0;
    const loaded = await this.#loaded();
    return { databaseQueries: context + shared + (loaded.has(Meter.module(reference)) ? 0 : 1) };
  }

  async took(reference: unknown): Promise<void> {
    await this.learned([Meter.module(reference)]);
  }

  async learned(modules: readonly string[]): Promise<void> {
    const loaded = await this.#loaded();
    for (const module of modules) loaded.add(module);
    this.state = { kind: "loaded", modules: loaded };
  }

  async modules(): Promise<string[]> {
    return [...(await this.#loaded())];
  }

  async #loaded(): Promise<Set<string>> {
    if (this.state.kind === "loaded") return this.state.modules;
    const { name } = await this.meta.getFunctionMetadata();
    const modules = new Set(this.state.kind === "handed" ? this.state.modules : []);
    modules.add(Meter.module(name));
    return modules;
  }
}
