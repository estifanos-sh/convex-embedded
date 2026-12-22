import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Hex } from "../lib/hex";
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
    private readonly loads: Loads,
    private state:
      | { kind: "unstarted" }
      | { kind: "handed"; readonly mask: string }
      | { kind: "loaded"; readonly bits: Uint8Array; readonly learned: Uint8Array },
  ) {}

  /** {@link Guarded} */
  static decode(this: void, ctx: object): Loaded | undefined {
    const held: unknown = Reflect.get(ctx, Loaded.#KEY);
    return held instanceof Loaded ? held : undefined;
  }

  on<Ctx extends object>(ctx: Ctx): Ctx {
    return Object.assign(ctx, { [Loaded.#KEY]: this });
  }

  async held(reference: unknown): Promise<Partial<Usage>> {
    const context = this.loads.of(reference).databaseQueries ?? LIMITS.callIndexRanges;
    const shared = this.state.kind === "unstarted" ? Loads.SHARED : 0;
    const { bits } = await this.#loaded();
    const at = this.loads.at(Meter.module(reference));
    const loaded = at !== undefined && Loaded.#has(bits, at);
    return { databaseQueries: context + shared + (loaded ? 0 : 1) };
  }

  /** {@link Guarded} */
  async took(reference: unknown): Promise<void> {
    const loaded = await this.#loaded();
    const at = this.loads.at(Meter.module(reference));
    if (at !== undefined && !Loaded.#has(loaded.bits, at)) {
      Loaded.#set(loaded.bits, at);
      Loaded.#set(loaded.learned, at);
    }
    this.state = loaded;
  }

  /** {@link Guarded} */
  async learned(mask: string): Promise<void> {
    const named = Hex.decode(mask) ?? new Uint8Array();
    if (named.every((byte) => byte === 0)) return;
    const loaded = await this.#loaded();
    for (const [at, byte] of named.entries()) {
      const fresh = byte & ~(loaded.bits[at] ?? 0);
      loaded.bits[at] = (loaded.bits[at] ?? 0) | byte;
      loaded.learned[at] = (loaded.learned[at] ?? 0) | fresh;
    }
    this.state = loaded;
  }

  /** {@link Guarded} */
  async mask(): Promise<string> {
    return Hex.encode((await this.#loaded()).bits);
  }

  /** {@link Guarded} */
  get delta(): string {
    return this.state.kind === "loaded" ? Hex.encode(this.state.learned) : "";
  }

  async #loaded(): Promise<{ kind: "loaded"; bits: Uint8Array; learned: Uint8Array }> {
    if (this.state.kind === "loaded") return this.state;
    const bits = new Uint8Array(this.loads.bytes);
    if (this.state.kind === "handed")
      bits.set((Hex.decode(this.state.mask) ?? []).slice(0, bits.length));
    const { name } = await this.meta.getFunctionMetadata();
    const own = this.loads.at(Meter.module(name));
    if (own !== undefined) Loaded.#set(bits, own);
    return { kind: "loaded", bits, learned: new Uint8Array(bits.length) };
  }

  static #has(this: void, bits: Uint8Array, at: number): boolean {
    return ((bits[at >> 3] ?? 0) & (1 << (at & 7))) !== 0;
  }

  static #set(this: void, bits: Uint8Array, at: number): void {
    bits[at >> 3] = (bits[at >> 3] ?? 0) | (1 << (at & 7));
  }
}
