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
  /**
   * By the id a block was first read under, which it keeps once its insert settles and it is
   * refiled: each write of it still to return, oldest first. A write that returns drops the ones
   * before it, so a block holds at most its writes in flight.
   */
  readonly #held = new Map<string, { sealed: Sealed }[]>();

  /**
   * `id`'s value: the latest this device wrote whose write is still to return, else `read`. A
   * refused write leaves the list, so the next write builds on the last value not refused.
   */
  value(id: string, read: Sealed): Sealed {
    const held = this.#held.get(id);
    return held?.[held.length - 1]?.sealed ?? read;
  }

  /** Holds `sealed` as `id`'s value until `call`, its write, returns. */
  write<T>(id: string, sealed: Sealed, call: Promise<T>): Promise<T> {
    const held = this.#held.get(id) ?? [];
    const write = { sealed };
    held.push(write);
    this.#held.set(id, held);
    const release = (applied: boolean): void => {
      const at = held.indexOf(write);
      if (at < 0) return;
      held.splice(applied ? 0 : at, applied ? at + 1 : 1);
      if (held.length === 0 && this.#held.get(id) === held) this.#held.delete(id);
    };
    return call.then(
      (answer) => {
        release(true);
        return answer;
      },
      (error: unknown) => {
        release(false);
        throw error;
      },
    );
  }
}
