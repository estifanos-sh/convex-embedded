import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { FunctionReference } from "convex/server";

import type { PlanGroup, PlanResult, ResolvePlanResult } from "../merge/plan";
import type { ContainerKind } from "../merge/operation";
import type { Field } from "./field";
import { Stage, type StagedGroup } from "./stage";

/** The one mutation surface a transaction commits through. */
export interface TransactionClient {
  mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result>;
}

/**
 * One atomic application transaction across several collaborative fields and ordinary rows.
 *
 * `stage` authors one group per field without applying it; `commit` runs one application
 * mutation that forwards every staged update through `ctx.db.field.merge` beside its row writes.
 * That mutation is the single atomic boundary: it commits locally as one store transaction, is
 * pushed as one envelope, and settles once. A refusal anywhere, including a requirement on any
 * one field at admission, publishes none of it and rolls every field and row back together. Each
 * staged field stays in progress until the transaction settles, so nothing else authors on it between
 * stage and commit.
 */
export class Transaction implements AsyncDisposable {
  readonly #settled = Promise.withResolvers<void>();
  readonly #fields = new Set<object>();
  readonly #authored: Promise<unknown>[] = [];
  #state: "open" | "committing" | "settled" = "open";

  constructor(private readonly client: TransactionClient) {
    this.#settled.promise.catch(() => undefined);
  }

  stage<S, K extends ContainerKind, Member, Result extends PlanResult>(
    field: Field<S, K, Member>,
    operations: (
      group: PlanGroup<K, Member>,
    ) => Result extends PromiseLike<unknown> ? never : Result,
  ): Promise<StagedGroup<S, ResolvePlanResult<Result>>> {
    if (this.#state !== "open") {
      return Promise.reject(
        new EmbeddedInvalidArgumentError("A transaction stages only before it commits"),
      );
    }
    if (this.#fields.has(field)) {
      return Promise.reject(
        new EmbeddedInvalidArgumentError("A transaction stages each field once"),
      );
    }
    this.#fields.add(field);
    const stage = new Stage<S, ResolvePlanResult<Result>>(this.#settled.promise);
    const authored = field.author(operations, stage);
    authored.catch((error: unknown) => stage.fail(error));
    this.#authored.push(authored.catch(() => undefined));
    return stage.staged;
  }

  async commit<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    if (this.#state !== "open")
      throw new EmbeddedInvalidArgumentError("A transaction commits once");
    this.#state = "committing";
    try {
      const result = await this.client.mutation(mutation, args);
      this.#settled.resolve();
      return result;
    } catch (error) {
      this.#settled.reject(error);
      throw error;
    } finally {
      this.#state = "settled";
      await Promise.all(this.#authored);
    }
  }

  async [Symbol.asyncDispose](): Promise<void> {
    if (this.#state !== "open") return;
    this.#state = "settled";
    this.#settled.reject(
      new EmbeddedInvalidArgumentError("The transaction closed without committing"),
    );
    await Promise.all(this.#authored);
  }
}
