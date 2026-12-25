import { KeyMap } from "./map";
import { type Inc } from "./key";
import { type Span } from "./text";

export class KeyMaps {
  readonly #maps = new Map<Inc, KeyMap>();

  insert(map: KeyMap): void {
    this.#maps.set(map.inc, map);
  }

  get all(): KeyMap[] {
    return [...this.#maps.values()];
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
