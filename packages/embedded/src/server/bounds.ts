import { ConvexError, type Infer, v } from "convex/values";
import type {
  AdvancedRunQueryOptions,
  ArgsAndOptions,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  GenericDataModel,
  GenericQueryCtx,
} from "convex/server";

import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_PROTOCOL_MISMATCH } from "../contract/wire";
import { base64, unbase64 } from "../lib/base64";
import { Hasher } from "../lib/digest";
import { Seal } from "../lib/seal";
import { Keyed } from "../lib/domain";
import { hostedError } from "../lib/error";
import type { EmbeddedComponent } from "./define";
import { Position } from "./position";
import { referencePath } from "./hosted";
import { Principal } from "./principal";
import { GET_SESSION } from "./session";
import type { Caller, Forged, Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

interface Bounded {
  lo?: ArrayBuffer | undefined;
  hi?: ArrayBuffer | undefined;
  edge?: ArrayBuffer | null | undefined;
}

/** {@link Sealed} */
export const keysValidator = () => v.object({ mac: v.bytes(), key: v.bytes(), caps: v.bytes() });
export type Keyring = Infer<ReturnType<typeof keysValidator>>;

interface Keys {
  id: Uint8Array;
  mac: Hasher;
  key: CryptoKey;
  caps: Seal;
}

const ID = 4;
const NONCE = 12;
const TAG = 16;

/** {@link Sealed} */
export class Bounds {
  readonly #sessions = new Map<string, Promise<unknown>>();
  #keys: Promise<Keys> | undefined;
  #ring: Promise<Keyring> | undefined;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly keys: EmbeddedComponent["rows"]["span" | "page"],
    ring?: Keyring,
  ) {
    this.#ring = ring === undefined ? undefined : Promise.resolve(ring);
  }

  async seal<T extends Bounded>(span: T): Promise<T> {
    return { ...span, ...(await this.#each(span, async (bound) => await this.#seal(bound))) };
  }

  async open<T extends Bounded>(span: T): Promise<T> {
    return { ...span, ...(await this.#each(span, async (bound) => await this.#open(bound))) };
  }

  /** {@link Caller} */
  observe<Ctx extends Pick<GenericQueryCtx<GenericDataModel>, "runQuery">>(ctx: Ctx): Ctx {
    const sessions = this.#sessions;
    const named = referencePath(GET_SESSION);
    const runQuery = <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> => {
      const answer = ctx.runQuery(query, ...args);
      const session: unknown = Reflect.get(Object(args[0]), "sessionId");
      if (
        Reflect.get(Object(args[1]), "useStaleSnapshot") !== true &&
        typeof session === "string" &&
        referencePath(query) === named
      )
        sessions.set(session, answer);
      return answer;
    };
    return { ...ctx, runQuery };
  }

  /** {@link Caller} */
  async identity(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<string | undefined> {
    return (await Principal.open(ctx, this.#sessions))?.key;
  }

  /** {@link Capability} */
  async caps(): Promise<Seal> {
    return (await this.read()).caps;
  }

  async cursor(position: Position): Promise<string> {
    return base64(new Uint8Array(await this.#seal(new TextEncoder().encode(position.encode()))));
  }

  async position(cursor: string): Promise<Position> {
    let bytes: Uint8Array<ArrayBuffer>;
    try {
      bytes = unbase64(cursor);
    } catch {
      throw Bounds.#forged();
    }
    const position = Position.decode(new TextDecoder().decode(await this.#open(bytes.buffer)));
    if (position === undefined) throw Bounds.#forged();
    return position;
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

  async #seal(bound: ArrayBuffer | Uint8Array<ArrayBuffer>): Promise<ArrayBuffer> {
    const { id, mac, key } = await this.read();
    const plain = new Uint8Array(bound);
    const nonce = mac.copy().fixed(plain).finish().slice(0, NONCE);
    const sealed = new Uint8Array(
      await crypto.subtle.encrypt({ name: "AES-GCM", iv: nonce }, key, plain),
    );
    const out = new Uint8Array(ID + NONCE + sealed.length);
    out.set(id);
    out.set(nonce, ID);
    out.set(sealed, ID + NONCE);
    return out.buffer;
  }

  async #open(sealed: ArrayBuffer): Promise<ArrayBuffer> {
    const { id, key } = await this.read();
    const bytes = new Uint8Array(sealed);
    if (bytes.length < ID + NONCE + TAG) throw Bounds.#forged();
    if (!id.every((byte, at) => bytes[at] === byte)) throw Bounds.#foreign();
    try {
      return await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: bytes.slice(ID, ID + NONCE) },
        key,
        bytes.slice(ID + NONCE),
      );
    } catch {
      throw Bounds.#forged();
    }
  }

  ring(): Promise<Keyring> {
    this.#ring ??= this.ctx.runQuery(this.keys, {});
    return this.#ring;
  }

  read(): Promise<Keys> {
    this.#keys ??= this.ring().then(async ({ mac, key, caps }) => {
      const hasher = Hasher.keyed(Keyed.SPAN, new Uint8Array(mac));
      return {
        caps: new Seal(new Uint8Array(caps)),
        id: hasher.copy().finish().slice(0, ID),
        mac: hasher,
        key: await crypto.subtle.importKey("raw", key, "AES-GCM", false, ["encrypt", "decrypt"]),
      };
    });
    return this.#keys;
  }

  static #foreign(this: void): ConvexError<{ code: string; expected: string[]; message: string }> {
    return new ConvexError({
      code: EMBEDDED_PROTOCOL_MISMATCH,
      expected: [CURRENT_WIRE_CONTRACT_ID],
      message: "A page's span bound or cursor is sealed under no secret the deployment holds.",
    });
  }

  /** {@link Forged} */
  static #forged(this: void) {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      "A page's span bound or cursor was not sealed by this deployment.",
    );
  }
}
