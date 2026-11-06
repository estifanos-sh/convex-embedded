import { ConvexError } from "convex/values";
import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_PROTOCOL_MISMATCH } from "../contract/wire";
import { Hasher } from "../lib/digest";
import { Keyed } from "../lib/domain";
import type { EmbeddedComponent } from "./define";
import type { Sealed } from "../../../../docs/spec/sync/pages.yaml";

interface Bounded {
  lo?: ArrayBuffer | undefined;
  hi?: ArrayBuffer | undefined;
  edge?: ArrayBuffer | null | undefined;
}

interface Keys {
  mac: Hasher;
  key: CryptoKey;
}

const NONCE = 12;
const TAG = 16;

/** {@link Sealed}: one page read's seal of its spans' bounds, its keys read at the first. */
export class Bounds {
  #keys: Promise<Keys> | undefined;

  constructor(
    private readonly ctx: GenericQueryCtx<GenericDataModel>,
    private readonly component: EmbeddedComponent,
  ) {}

  async seal<T extends Bounded>(span: T): Promise<T> {
    return { ...span, ...(await this.#each(span, async (bound) => await this.#seal(bound))) };
  }

  async open<T extends Bounded>(span: T): Promise<T> {
    return { ...span, ...(await this.#each(span, async (bound) => await this.#open(bound))) };
  }

  async #each(
    span: Bounded,
    each: (bound: ArrayBuffer) => Promise<ArrayBuffer>,
  ): Promise<Partial<Record<"lo" | "hi" | "edge", ArrayBuffer>>> {
    const out: Partial<Record<"lo" | "hi" | "edge", ArrayBuffer>> = {};
    if (span.lo !== undefined) out.lo = await each(span.lo);
    if (span.hi !== undefined) out.hi = await each(span.hi);
    if (span.edge !== undefined && span.edge !== null) out.edge = await each(span.edge);
    return out;
  }

  async #seal(bound: ArrayBuffer): Promise<ArrayBuffer> {
    const { mac, key } = await this.#read();
    const nonce = mac.copy().fixed(new Uint8Array(bound)).finish().slice(0, NONCE);
    const sealed = new Uint8Array(
      await crypto.subtle.encrypt({ name: "AES-GCM", iv: nonce }, key, bound),
    );
    const out = new Uint8Array(NONCE + sealed.length);
    out.set(nonce);
    out.set(sealed, NONCE);
    return out.buffer;
  }

  async #open(sealed: ArrayBuffer): Promise<ArrayBuffer> {
    const { key } = await this.#read();
    const bytes = new Uint8Array(sealed);
    if (bytes.length < NONCE + TAG) throw Bounds.#foreign();
    try {
      return await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: bytes.slice(0, NONCE) },
        key,
        bytes.slice(NONCE),
      );
    } catch {
      throw Bounds.#foreign();
    }
  }

  #read(): Promise<Keys> {
    this.#keys ??= this.ctx.runQuery(this.component.rows.span, {}).then(async ({ mac, key }) => ({
      mac: Hasher.keyed(Keyed.SPAN, new Uint8Array(mac)),
      key: await crypto.subtle.importKey("raw", key, "AES-GCM", false, ["encrypt", "decrypt"]),
    }));
    return this.#keys;
  }

  static #foreign(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message: "A page's span bound is sealed under no secret the deployment holds.",
    });
  }
}
