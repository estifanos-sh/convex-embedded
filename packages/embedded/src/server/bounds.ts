import type {
  AdvancedRunQueryOptions,
  ArgsAndOptions,
  FunctionArgs,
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
import type { Abreast, Caller, Sealed } from "../../../../docs/spec/sync/pages.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

type Keys = EmbeddedComponent["rows"]["page"];
type Texts = EmbeddedComponent["chunks"]["abreast"];

/** {@link Sealed} */
export class Bounds {
  readonly #users = new Map<string, string | undefined>();
  #sessioned = false;
  #caps: Promise<Seal> | undefined;
  #ring: Promise<FunctionReturnType<Keys>> | undefined;
  #observed = false;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly keys: Keys,
  ) {}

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
        users.set(session, Principal.user(read));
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
  async principal(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<Principal | undefined> {
    this.#observed = true;
    return await Principal.open(ctx, this.#users);
  }

  /** {@link Sealed} */
  ring(): Promise<FunctionReturnType<Keys>> {
    this.#ring ??= this.ctx.runQuery(this.keys, {});
    return this.#ring;
  }

  /** {@link Abreast} */
  async abreast(
    texts: Texts,
    asked: FunctionArgs<Texts>,
  ): Promise<FunctionReturnType<Texts>["texts"]> {
    const crossed = this.ctx.runQuery(texts, asked);
    this.#ring ??= crossed;
    return (await crossed).texts;
  }

  /** {@link Capability} */
  async caps(): Promise<Seal> {
    this.#caps ??= this.ring().then(({ caps }) => new Seal(new Uint8Array(caps)));
    return await this.#caps;
  }
}
