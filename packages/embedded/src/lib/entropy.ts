import { Hex } from "./digest";
import { EmbeddedInvalidArgumentError } from "./error";

const INTEGER_VIEWS = new Set([
  "Int8Array",
  "Uint8Array",
  "Uint8ClampedArray",
  "Int16Array",
  "Uint16Array",
  "Int32Array",
  "Uint32Array",
  "BigInt64Array",
  "BigUint64Array",
]);

function rejectFill(message: string, name: string): never {
  if (typeof DOMException === "function") throw new DOMException(message, name);
  const error = new EmbeddedInvalidArgumentError(message);
  error.name = name;
  throw error;
}

/**
 * A replay's `Math.random` and `crypto` draws: the device engine's generator (`crates/runtime`,
 * `Random`), a 32-bit counter hashed to a word a draw, so the replay draws what its device drew.
 */
export class EntropyStream {
  constructor(public state: number) {}

  /** The stream a replicated mutation's seed starts. */
  static seeded(this: void, seed: string): EntropyStream {
    let state = 2_166_136_261;
    for (let index = 0; index < seed.length; index += 1) {
      state = Math.imul(state ^ seed.charCodeAt(index), 16_777_619);
    }
    return new EntropyStream(state >>> 0);
  }

  word(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let value = this.state;
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return (value ^ (value >>> 14)) >>> 0;
  }

  random(): number {
    return this.word() / 4_294_967_296;
  }

  uuid(): `${string}-${string}-${string}-${string}-${string}` {
    const b = this.#bytes(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    const hex = Hex.encode(b);
    return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
  }

  fill<T extends ArrayBufferView>(view: T): T {
    if (!INTEGER_VIEWS.has(view?.constructor?.name ?? "")) {
      rejectFill("The data argument must be an integer-type TypedArray", "TypeMismatchError");
    }
    if (view.byteLength > 65_536) {
      rejectFill("The requested length exceeds 65,536 bytes", "QuotaExceededError");
    }
    new Uint8Array(view.buffer, view.byteOffset, view.byteLength).set(this.#bytes(view.byteLength));
    return view;
  }

  #bytes(length: number): Uint8Array {
    const out = new Uint8Array(length);
    for (let index = 0; index < length; index += 4) {
      const value = this.word();
      out[index] = value & 0xff;
      if (index + 1 < length) out[index + 1] = (value >>> 8) & 0xff;
      if (index + 2 < length) out[index + 2] = (value >>> 16) & 0xff;
      if (index + 3 < length) out[index + 3] = (value >>> 24) & 0xff;
    }
    return out;
  }
}

export async function withEntropy<T>(
  mutationTime: number,
  stream: EntropyStream,
  run: () => T | Promise<T>,
): Promise<T> {
  const realNow = Date.now;
  const realRandom = Math.random;
  const crypto = globalThis.crypto;
  // Each member is put back as the very property it was, never rebound: a host that installs them
  // as own properties (Expo's crypto on Hermes) would otherwise gain one more bound layer, and its
  // name one more "bound ", every replicated mutation.
  const uuid = crypto ? Object.getOwnPropertyDescriptor(crypto, "randomUUID") : undefined;
  const fill = crypto ? Object.getOwnPropertyDescriptor(crypto, "getRandomValues") : undefined;
  const realDate = Date;
  const dateDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Date");
  const frozen = Math.trunc(mutationTime);
  Date.now = () => frozen;
  // The device's `Date` (`crates/runtime`, `date`) reads the run's clock for `new Date()` and
  // `Date()` and builds the original's instance whatever `new.target` is; so does this.
  globalThis.Date = new Proxy(realDate, {
    construct: (target, args) => Reflect.construct(target, args.length === 0 ? [frozen] : args),
    apply: (target) => new target(frozen).toString(),
  });
  Math.random = () => stream.random();
  if (crypto) {
    crypto.randomUUID = () => stream.uuid();
    crypto.getRandomValues = (view) => (view === null ? view : stream.fill(view));
  }
  try {
    return await run();
  } finally {
    if (dateDescriptor) Object.defineProperty(globalThis, "Date", dateDescriptor);
    realDate.now = realNow;
    Math.random = realRandom;
    if (crypto) {
      if (uuid) Object.defineProperty(crypto, "randomUUID", uuid);
      else Reflect.deleteProperty(crypto, "randomUUID");
      if (fill) Object.defineProperty(crypto, "getRandomValues", fill);
      else Reflect.deleteProperty(crypto, "getRandomValues");
    }
  }
}

const GATE = Symbol.for("@estifanos-sh/convex-embedded/entropy");

/**
 * The one span at a time a process may hold frozen time and randomness. The patched values are
 * process globals, so two clients in one process that each froze them would restore each other's
 * frozen clock as the real one. The gate lives on `globalThis` for the same reason: what it guards
 * is global, and every copy of this module must share it.
 */
export class Entropy {
  #tail: Promise<void> = Promise.resolve();

  static get process(): Entropy {
    const holder = globalThis as { [GATE]?: Entropy };
    return (holder[GATE] ??= new Entropy());
  }

  async run<T>(mutationTime: number, seed: string, run: () => T | Promise<T>): Promise<T> {
    const previous = this.#tail;
    let release!: () => void;
    const held = new Promise<void>((resolve) => (release = resolve));
    this.#tail = previous.then(() => held);
    await previous;
    try {
      return await withEntropy(mutationTime, EntropyStream.seeded(seed), run);
    } finally {
      release();
    }
  }

  /** Resolves once no span is frozen, including spans that begin while waiting. */
  async settle(): Promise<void> {
    let tail: Promise<void>;
    do {
      tail = this.#tail;
      await tail;
    } while (tail !== this.#tail);
  }
}
