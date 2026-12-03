/**
 * The records the deployment's chunk fields apply while open (`Field.apply`): each record's
 * admission, a rebuild's replay of the records before it, and each correction, one call a record.
 */
import { Field } from "../../src/component/chunked/field";

export class Applies {
  count = 0;
  readonly #apply: unknown = Reflect.get(Field.prototype, "apply");

  open(): this {
    const apply = this.#apply;
    if (typeof apply !== "function") return this;
    const count = (): void => {
      this.count += 1;
    };
    Reflect.set(Field.prototype, "apply", function (this: Field, ...args: unknown[]): unknown {
      count();
      return Reflect.apply(apply, this, args);
    });
    return this;
  }

  close(): void {
    Reflect.set(Field.prototype, "apply", this.#apply);
  }
}
