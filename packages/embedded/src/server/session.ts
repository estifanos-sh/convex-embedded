import {
  type AdvancedRunQueryOptions,
  type ArgsAndOptions,
  componentsGeneric,
  type FunctionReference,
  type FunctionReference_future,
  type FunctionReturnType,
  type GenericDataModel,
  type GenericQueryCtx,
  type UserIdentity,
} from "convex/server";
import { type Infer, v } from "convex/values";

import { Value } from "../client/value";
import { referencePath } from "./hosted";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";

/** {@link Principal} */
export const GET_SESSION: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;

/** {@link Hold}: the caller's session as a push read it once. */
export const sessionValidator = () => v.object({ session: v.string(), answer: v.any() });
export type Read = Infer<ReturnType<typeof sessionValidator>>;

/** {@link Principal} */
export class Session {
  /** {@link Hold} */
  readonly read: Read | undefined;

  constructor(read: Read | undefined) {
    this.read = read;
  }

  /** {@link Principal} */
  static decode(
    this: void,
    identity: Pick<UserIdentity, "issuer" | "subject">,
  ): string | undefined {
    const cloud = process.env.CONVEX_CLOUD_URL?.replace(/\/+$/, "");
    return cloud !== undefined && cloud !== "" && identity.issuer === `${cloud}/components/auth`
      ? identity.subject
      : undefined;
  }

  /** {@link Hold}: the caller's session, read once, where its identity names one. */
  static async open(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<Session> {
    const identity = await ctx.auth.getUserIdentity();
    const session = identity === null ? undefined : Session.decode(identity);
    return new Session(
      session === undefined
        ? undefined
        : { session, answer: await ctx.runQuery(GET_SESSION, { sessionId: session }) },
    );
  }

  /** {@link Hold}: `ctx` with every read of this session answered by a copy of it of its own,
   * as Convex answers each read. */
  served<Ctx extends Pick<GenericQueryCtx<GenericDataModel>, "runQuery">>(ctx: Ctx): Ctx {
    const { read } = this;
    if (read === undefined) return ctx;
    const named = referencePath(GET_SESSION);
    const { answer }: { answer: FunctionReturnType<typeof GET_SESSION> } = read;
    const runQuery = <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> =>
      referencePath(query) === named &&
      Reflect.get(Object(args[0]), "sessionId") === read.session &&
      Reflect.get(Object(args[1]), "useStaleSnapshot") !== true
        ? Promise.resolve(Value.clone(answer))
        : ctx.runQuery(query, ...args);
    return { ...ctx, runQuery };
  }
}
