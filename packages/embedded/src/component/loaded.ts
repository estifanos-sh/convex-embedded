import type { Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { Hex } from "../lib/hex";
import { Loads } from "./loads";
import { Meter } from "./meter";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

type Meta = { getFunctionMetadata(): Promise<{ name: string }> };

type Masks = { readonly bits: Uint8Array; readonly learned: Uint8Array };

/** {@link Guarded}, {@link Nested} */
export class Loaded {
  static readonly #KEY = Symbol("embeddedLoaded");

  constructor(
    private readonly meta: Meta,
    private readonly loads: Loads,
    private state:
      | { kind: "unstarted" }
      | { kind: "handed"; readonly mask: string }
      | { kind: "opened"; readonly masks: Promise<Masks> }
      | { kind: "loaded"; readonly masks: Promise<Masks> },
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
    const { kind } = this.state;
    return this.#held(reference, kind === "unstarted" || kind === "opened", await this.#masks());
  }

  /** {@link Guarded} */
  async admit(reference: unknown, hold: (reserve: Partial<Usage>) => void): Promise<void> {
    const masks = await this.#masks();
    const state = this.state;
    hold(this.#held(reference, state.kind === "opened", masks));
    if (state.kind === "opened") this.state = { kind: "loaded", masks: state.masks };
    const at = this.loads.at(Meter.module(reference));
    if (at !== undefined && !Loaded.#has(masks.bits, at)) {
      Loaded.#set(masks.bits, at);
      Loaded.#set(masks.learned, at);
    }
  }

  #held(reference: unknown, first: boolean, { bits }: Masks): Partial<Usage> {
    const context = this.loads.of(reference).databaseQueries ?? LIMITS.callIndexRanges;
    const at = this.loads.at(Meter.module(reference));
    const loaded = at !== undefined && Loaded.#has(bits, at);
    return { databaseQueries: context + (first ? Loads.SHARED : 0) + (loaded ? 0 : 1) };
  }

  /** {@link Nested} */
  async reads(module: string, transport: unknown): Promise<boolean | undefined> {
    const { bits, learned } = await this.#masks();
    const own = this.loads.at(module);
    if (own === undefined) return undefined;
    const carried = this.loads.at(Meter.module(transport));
    if (Loaded.#has(bits, own) || (carried !== undefined && Loaded.#has(bits, carried)))
      return false;
    Loaded.#set(bits, own);
    Loaded.#set(learned, own);
    return true;
  }

  /** {@link Guarded} */
  async learned(mask: string): Promise<void> {
    const named = Hex.decode(mask) ?? new Uint8Array();
    if (named.every((byte) => byte === 0)) return;
    const masks = this.#masks();
    this.state = { kind: "loaded", masks };
    const { bits, learned } = await masks;
    for (const [at, byte] of named.entries()) {
      learned[at] = (learned[at] ?? 0) | (byte & ~(bits[at] ?? 0));
      bits[at] = (bits[at] ?? 0) | byte;
    }
  }

  /** {@link Guarded} */
  async mask(): Promise<string> {
    return Hex.encode((await this.#masks()).bits);
  }

  /** {@link Guarded} */
  async delta(): Promise<string> {
    const state = this.state;
    if (state.kind === "unstarted" || state.kind === "handed") return "";
    const { learned } = await state.masks;
    return learned.some((byte) => byte !== 0) ? Hex.encode(learned) : "";
  }

  #masks(): Promise<Masks> {
    const state = this.state;
    if (state.kind === "opened" || state.kind === "loaded") return state.masks;
    const masks = this.#read(state.kind === "handed" ? state.mask : "");
    this.state = state.kind === "unstarted" ? { kind: "opened", masks } : { kind: "loaded", masks };
    return masks;
  }

  async #read(mask: string): Promise<Masks> {
    const bits = new Uint8Array(this.loads.bytes);
    bits.set((Hex.decode(mask) ?? []).slice(0, bits.length));
    const { name } = await this.meta.getFunctionMetadata();
    const own = this.loads.at(Meter.module(name));
    if (own !== undefined) Loaded.#set(bits, own);
    return { bits, learned: new Uint8Array(bits.length) };
  }

  static #has(this: void, bits: Uint8Array, at: number): boolean {
    return ((bits[at >> 3] ?? 0) & (1 << (at & 7))) !== 0;
  }

  static #set(this: void, bits: Uint8Array, at: number): void {
    bits[at >> 3] = (bits[at >> 3] ?? 0) | (1 << (at & 7));
  }
}
