import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Loads } from "./loads";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

type Meta = { getFunctionMetadata(): Promise<{ name: string }> };

/** {@link Guarded}, {@link Nested} */
export class Loaded {
  constructor(
    private state:
      | { kind: "unstarted" }
      | { kind: "started" }
      | { kind: "loaded"; readonly modules: Set<string> },
  ) {}

  async held(meta: Meta, loads: Loads, reference: unknown): Promise<Partial<Usage>> {
    const context = loads.of(reference).databaseQueries ?? LIMITS.callIndexRanges;
    const shared = this.state.kind === "unstarted" ? Loads.SHARED : 0;
    const loaded = await this.#loaded(meta);
    return { databaseQueries: context + shared + (loaded.has(Meter.module(reference)) ? 0 : 1) };
  }

  async took(meta: Meta, reference: unknown): Promise<void> {
    const modules = await this.#loaded(meta);
    modules.add(Meter.module(reference));
    this.state = { kind: "loaded", modules };
  }

  async #loaded(meta: Meta): Promise<Set<string>> {
    if (this.state.kind === "loaded") return this.state.modules;
    const { name } = await meta.getFunctionMetadata();
    return new Set([Meter.module(name)]);
  }
}
