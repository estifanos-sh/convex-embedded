import type { Props } from "./kinds.ts";
import { typed, type Rich } from "./rich.ts";

/** A private block's opened value, as `blocks:sealedWrite` seals it whole. */
export type Plain = { readonly content: Rich; readonly props: Props };

/** A private block's type and opened value. */
export type Sealed = { readonly type: string; readonly value: Plain };

/** `content`'s marks laid onto `text`, which the editor shows. */
export function shown(content: Rich, text: string): Rich {
  return content.text === text ? content : typed(content, undefined, text);
}

/**
 * The values this device wrote to a private space's blocks. A handler sees a private block only as
 * its envelope (docs/spec/fields/sealed.yaml, Blind), so the editor computes each block's next value
 * itself and writes it whole through a replicated mutation, which the client orders and keeps from
 * its call; each write is computed on the last one this device made, held from its call until the
 * last write of its block returns, when the block's row answers at or after it
 * (docs/spec/mutations/settlement.yaml, Answered).
 */
export class Written {
  /** By the id a block was first read under, which it keeps once its insert settles and it is refiled. */
  readonly #held = new Map<string, Sealed & { writes: number }>();

  /** `id`'s value: the latest this device wrote while a write of it is still to return, else `read`. */
  value(id: string, read: Sealed): Sealed {
    return this.#held.get(id) ?? read;
  }

  /** Holds `sealed` as `id`'s value until `call`, its write, returns. */
  write<T>(id: string, sealed: Sealed, call: Promise<T>): Promise<T> {
    const writes = (this.#held.get(id)?.writes ?? 0) + 1;
    this.#held.set(id, { ...sealed, writes });
    const release = (): void => {
      const held = this.#held.get(id);
      if (held === undefined) return;
      if (held.writes <= 1) this.#held.delete(id);
      else this.#held.set(id, { ...held, writes: held.writes - 1 });
    };
    return call.then(
      (answer) => {
        release();
        return answer;
      },
      (error: unknown) => {
        release();
        throw error;
      },
    );
  }
}
