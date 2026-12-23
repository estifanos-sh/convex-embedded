import { type Infer, v } from "convex/values";
import type {
  AdvancedRunQueryOptions,
  ArgsAndOptions,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  GenericDataModel,
  GenericQueryCtx,
} from "convex/server";

import { Seal } from "../lib/seal";
import type { EmbeddedComponent } from "./define";
import { referencePath } from "./hosted";
import { Principal } from "./principal";
import { GET_SESSION, Session } from "./session";
import type { Caller, Sealed, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Sealed} */
export const keysValidator = () => v.object({ caps: v.bytes() });
export type Keyring = Infer<ReturnType<typeof keysValidator>>;

/** {@link Sealed} */
export class Bounds {
  readonly #users = new Map<string, string>();
  #sessioned = false;
  #caps: Promise<Seal> | undefined;
  #ring: Promise<Keyring> | undefined;
  #observed = false;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly keys: EmbeddedComponent["rows"]["span" | "page"],
    ring?: Keyring,
    /** {@link Unreturned} */
    private readonly slotted?: { identity: string; digest: string },
  ) {
    this.#ring = ring === undefined ? undefined : Promise.resolve(ring);
  }

  /** {@link Caller} */
  observe<Ctx extends Pick<GenericQueryCtx<GenericDataModel>, "runQuery">>(ctx: Ctx): Ctx {
    const users = this.#users;
    const named = referencePath(GET_SESSION);
    const runQuery = <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> => {
      if (referencePath(query) !== named) return ctx.runQuery(query, ...args);
      const session: unknown = Reflect.get(Object(args[0]), "sessionId");
      if (Reflect.get(Object(args[1]), "useStaleSnapshot") === true || typeof session !== "string")
        return ctx.runQuery(query, ...args);
      this.#sessioned = true;
      if (!Session.same(args, session)) return ctx.runQuery(query, ...args);
      return ctx.runQuery(GET_SESSION, { sessionId: session }).then((read: unknown) => {
        const user = Principal.user(read);
        if (user !== undefined) users.set(session, user);
        return read;
      });
    };
    const auth: unknown = Reflect.get(ctx, "auth");
    const getUserIdentity: unknown = Reflect.get(Object(auth), "getUserIdentity");
    if (typeof getUserIdentity !== "function") return { ...ctx, runQuery };
    const observing = {
      ...Object(auth),
      getUserIdentity: (...asked: unknown[]): unknown => {
        this.#observed = true;
        return Reflect.apply(getUserIdentity, auth, asked);
      },
    };
    return { ...ctx, runQuery, auth: observing };
  }

  /** {@link Caller} */
  absorb(observed: boolean): void {
    this.#observed ||= observed;
  }

  /** {@link Caller} */
  get observed(): boolean {
    return this.#observed || this.#sessioned;
  }

  /** {@link Caller} */
  async identity(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<string | undefined> {
    this.#observed = true;
    return (await Principal.open(ctx, this.#users))?.key;
  }

  /** {@link Unreturned}, {@link Caller} */
  async withheld(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">,
    argued: string | undefined,
  ): Promise<string | undefined> {
    const { slotted } = this;
    if (slotted === undefined) return argued;
    if (!this.observed) return slotted.digest;
    const identity = Principal.token(await ctx.auth.getUserIdentity());
    return slotted.identity === identity ? slotted.digest : argued;
  }

  ring(): Promise<Keyring> {
    this.#ring ??= this.ctx.runQuery(this.keys, {});
    return this.#ring;
  }

  /** {@link Capability} */
  async caps(): Promise<Seal> {
    this.#caps ??= this.ring().then(({ caps }) => new Seal(new Uint8Array(caps)));
    return await this.#caps;
  }
}
