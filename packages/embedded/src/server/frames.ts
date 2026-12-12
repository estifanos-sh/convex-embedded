import type { Frame } from "../component/viewed";
import type { Framed } from "../../../../docs/spec/mutations/nested.yaml";

type Held = { readonly frame: Frame };

/** {@link Framed} */
export class Frames<T extends Held> {
  readonly #below = new Map<string, T[]>();

  constructor(held: Iterable<T>) {
    for (const item of held) {
      const [call] = item.frame;
      if (call === undefined) continue;
      const key = Frames.key(call.function, call.index);
      const items = this.#below.get(key);
      if (items === undefined) this.#below.set(key, [item]);
      else items.push(item);
    }
  }

  within(key: string): T[] {
    return (this.#below.get(key) ?? []).map((item) => ({ ...item, frame: item.frame.slice(1) }));
  }

  static key(this: void, name: string, index: number): string {
    return `${index}:${name}`;
  }

  static function(this: void, name: string): string {
    return name.endsWith(DEFAULT) ? name.slice(0, -DEFAULT.length) : name;
  }
}

const DEFAULT = ":default";
