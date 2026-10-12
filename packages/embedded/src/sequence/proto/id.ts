/**
 * Identities (protocol §2.1): a writer is a namespace byte and a 16-byte author id; a scalar is
 * its writer and the writer's clock. `crates/proto/src/id.rs` is the same.
 */
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";

const encoder = new TextEncoder();

export class Hash {
  /** `u32be(len) ‖ bytes`. */
  static lp(bytes: Uint8Array): Uint8Array {
    const out = new Uint8Array(bytes.length + 4);
    new DataView(out.buffer).setUint32(0, bytes.length);
    out.set(bytes, 4);
    return out;
  }

  /** `H(domain, parts)`: SHA-256 over the length-prefixed domain name, then the parts. */
  static of(domain: string, ...parts: Uint8Array[]): Uint8Array {
    const name = Hash.lp(encoder.encode(`convex-embedded/proto/${domain}`));
    const length = parts.reduce((sum, part) => sum + part.length, name.length);
    const all = new Uint8Array(length);
    all.set(name, 0);
    let at = name.length;
    for (const part of parts) {
      all.set(part, at);
      at += part.length;
    }
    return new Hasher(Domain.FILE).fixed(all).finish();
  }
}

export class Writer {
  constructor(readonly bytes: Uint8Array) {}

  static replica(deployment: string, replica: string): Writer {
    const digest = Hash.of(
      "author",
      Hash.lp(encoder.encode(deployment)),
      Hash.lp(encoder.encode(replica)),
    );
    const bytes = new Uint8Array(17);
    bytes[0] = 0x01;
    bytes.set(digest.subarray(0, 16), 1);
    return new Writer(bytes);
  }

  static deployment(): Writer {
    const bytes = new Uint8Array(17);
    bytes[0] = 0x02;
    return new Writer(bytes);
  }

  get hex(): string {
    return Array.from(this.bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  }
}

/**
 * An element: `writer ‖ u64be(clock)`, the clock its writer's replica advances by one for each
 * scalar it inserts, across its records and fields (§2.1, finding 12).
 */
export class Scalar {
  constructor(
    readonly writer: Writer,
    readonly clock: number,
  ) {}

  get bytes(): Uint8Array {
    const out = new Uint8Array(25);
    out.set(this.writer.bytes, 0);
    new DataView(out.buffer).setBigUint64(17, BigInt(this.clock));
    return out;
  }

  static decode(bytes: Uint8Array): Scalar | undefined {
    if (bytes.length !== 25) return undefined;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    return new Scalar(new Writer(bytes.slice(0, 17)), Number(view.getBigUint64(17)));
  }

  add(by: number): Scalar {
    return new Scalar(this.writer, this.clock + by);
  }

  equals(other: Scalar | undefined): boolean {
    return (
      other !== undefined && this.clock === other.clock && this.writer.hex === other.writer.hex
    );
  }

  /** Whether `next` is the scalar right after this one in its writer's clock. */
  precedes(next: Scalar): boolean {
    return this.clock + 1 === next.clock && this.writer.hex === next.writer.hex;
  }
}
