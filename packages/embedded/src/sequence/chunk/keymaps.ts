import { KeyMap } from "./map";
import { type El, type Inc, type Run } from "./key";
import { type Span } from "./text";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";

export class KeyMaps {
  readonly #maps = new Map<Inc, KeyMap>();

  insert(map: KeyMap): void {
    this.#maps.set(map.inc, map);
  }

  get all(): KeyMap[] {
    return [...this.#maps.values()];
  }

  /** {@link Floor} */
  below(floor: Inc): Inc[] {
    return [...this.#maps.keys()].filter((inc) => inc < floor);
  }

  /** {@link Floor} */
  remove(inc: Inc): void {
    this.#maps.delete(inc);
  }

  clone(): KeyMaps {
    const out = new KeyMaps();
    for (const map of this.#maps.values()) out.insert(map);
    return out;
  }

  standing(run: Run, off: number): [Run, number] | undefined {
    let now: [Run, number] | undefined = [run, off];
    for (;;) {
      const first: El | undefined = now?.[0][0];
      const map: KeyMap | undefined = first?.kind === "inc" ? this.#maps.get(first.inc) : undefined;
      if (now === undefined || map === undefined) return now;
      now = map.step(now[0], now[1]);
    }
  }

  current(span: Span, upto: number, read: Set<Inc>): Span[] {
    const first = span.run[0];
    if (first?.kind !== "inc") return [span];
    const map = this.#maps.get(first.inc);
    if (map === undefined || map.at >= upto) return [span];
    read.add(first.inc);
    const out: Span[] = [];
    for (const each of map.moved(span)) out.push(...this.current(each, upto, read));
    return out;
  }
}
