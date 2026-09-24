import type { GroupId } from "../merge/binding";

/**
 * One field's contribution to a {@link Transaction}: the opaque update the transaction's mutation forwards
 * through `ctx.db.field.merge`, and the group it becomes. The group exists only once the transaction
 * commits; a refused or abandoned transaction authors nothing and the field's next group reuses its
 * counter.
 *
 * @typeParam S The field scope.
 * @typeParam Result The plan callback's resolved result.
 */
export interface StagedGroup<S, Result> {
  readonly update: ArrayBuffer;
  readonly id: GroupId<S>;
  readonly result: Result;
}

/**
 * The hand-off between one `field.author` and the transaction that stages it: the field carries its
 * authored group here and keeps the group in progress until the transaction settles.
 *
 * @internal
 */
export class Stage<S, Result> {
  readonly #staged = Promise.withResolvers<StagedGroup<S, Result>>();

  constructor(private readonly settled: Promise<void>) {}

  get staged(): Promise<StagedGroup<S, Result>> {
    return this.#staged.promise;
  }

  carry(staged: StagedGroup<S, Result>): Promise<void> {
    this.#staged.resolve(Object.freeze(staged));
    return this.settled;
  }

  fail(error: unknown): void {
    this.#staged.reject(error);
  }
}
