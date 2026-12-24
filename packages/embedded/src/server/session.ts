import {
  type AdvancedRunQueryOptions,
  type ArgsAndOptions,
  componentsGeneric,
  type FunctionReference,
  type FunctionReference_future,
  type FunctionReturnType,
  type GenericDataModel,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type UserIdentity,
} from "convex/server";
import { type Infer, v } from "convex/values";

import { Value } from "../client/value";
import { applicationName, componentPath, installedPath, referencePath } from "./hosted";
import { Settles } from "./settles";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Session as Bound } from "../../../../docs/spec/mutations/admission.yaml";

/** {@link Principal} */
export const GET_SESSION: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;

/** {@link Hold} */
export const sessionValidator = () => v.object({ session: v.string(), answer: v.any() });
export type Read = Infer<ReturnType<typeof sessionValidator>>;

/** {@link Principal} */
export class Session {
  static readonly #AUTH = `${installedPath(GET_SESSION)?.split("/")[0] ?? ""}/`;
  /** {@link Hold} */
  #read: Read | undefined;
  /** {@link Bound} */
  #called = false;

  constructor(read: Read | undefined) {
    this.#read = read;
  }

  /** {@link Hold} */
  get read(): Read | undefined {
    return this.#read;
  }

  /** {@link Bound} */
  get asked(): boolean {
    return this.#read !== undefined || this.#called;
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

  /** {@link Hold} */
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

  /** {@link Hold}, {@link Bound} */
  served<
    Ctx extends Pick<GenericMutationCtx<GenericDataModel>, "auth" | "runQuery" | "runMutation">,
  >(ctx: Ctx): Ctx {
    const named = referencePath(GET_SESSION);
    const runQuery = async <
      Query extends
        | FunctionReference<"query", "public" | "internal">
        | FunctionReference_future<"query", "public" | "internal">,
    >(
      query: Query,
      ...args: ArgsAndOptions<Query, AdvancedRunQueryOptions>
    ): Promise<FunctionReturnType<Query>> => {
      if (referencePath(query) === named) {
        const read = this.#read ?? (await this.#take(ctx, args));
        if (read !== undefined && Session.same(args, read.session)) {
          const { answer }: { answer: FunctionReturnType<typeof GET_SESSION> } = read;
          return Value.clone(answer);
        }
      }
      this.#call(query);
      return await ctx.runQuery(query, ...args);
    };
    const runMutation: Ctx["runMutation"] = async (mutation, ...args) => {
      this.#call(mutation);
      return await ctx.runMutation(mutation, ...args);
    };
    return { ...ctx, runQuery, runMutation };
  }

  /** {@link Bound} */
  #call(reference: unknown): void {
    const installed = installedPath(reference);
    const own =
      componentPath(reference) !== undefined ||
      applicationName(reference)?.startsWith(`${Settles.MODULE}:`) === true;
    if (!own && (installed === undefined || installed.startsWith(Session.#AUTH)))
      this.#called = true;
  }

  /** {@link Bound} */
  async #take(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
    args: readonly unknown[],
  ): Promise<Read | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    const session = identity === null ? undefined : Session.decode(identity);
    if (session === undefined || !Session.same(args, session)) return undefined;
    this.#read = { session, answer: await ctx.runQuery(GET_SESSION, { sessionId: session }) };
    return this.#read;
  }

  /** {@link Hold} */
  static same(this: void, args: readonly unknown[], session: string): boolean {
    const [given, options] = args;
    return (
      (options === undefined ||
        (typeof options === "object" && options !== null && Object.keys(options).length === 0)) &&
      typeof given === "object" &&
      given !== null &&
      Object.keys(given).length === 1 &&
      Reflect.get(given, "sessionId") === session
    );
  }
}
