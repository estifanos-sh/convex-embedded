/**
 * What a stored value's marker records: its deepest object's level below it, what holding it
 * costs, and its size as Convex measures it (`DocumentSize.value`), a document's with the `_id`
 * it holds. An array or object a page answered also records where the page holds it (`source`):
 * its records from `rows` to `rowsEnd` and its strings' text from `text` to `textEnd`, which a
 * write that carries it back copies (`Writer.stored`) instead of encoding it again.
 */
export class StoredMark {
  constructor(
    readonly depth: number,
    readonly bytes: number,
    readonly size: number,
    readonly source?: Uint8Array,
    readonly rows = 0,
    readonly rowsEnd = 0,
    readonly text = 0,
    readonly textEnd = 0,
  ) {}
}

/** A base whose constructor answers the object it is handed, so a subclass's fields land on it. */
class Target {
  constructor(target: object) {
    return target;
  }
}

/**
 * The {@link StoredMark} of a frozen, binary-free document, or array or object inside one, the
 * store's row decoder built from bytes the artifact checked when it stored them. A check shares
 * such a value without walking it again, bounding only its depth and adding its size, and a
 * freeze answers its cost: a write that carries a read value back walks only what it changed.
 * The mark is a private field of the value: no key listing, spread, copy or clone carries it, so
 * only what the decoder built is marked, and adding it is an ordinary property add where a
 * non-enumerable symbol needs a `defineProperty` call for every value.
 */
export class Stored extends Target {
  readonly #mark: StoredMark;

  private constructor(target: object, mark: StoredMark) {
    super(target);
    this.#mark = mark;
  }

  static write(target: object, mark: StoredMark): void {
    void new Stored(target, mark);
  }

  static read(value: object): StoredMark | undefined {
    return #mark in value ? value.#mark : undefined;
  }
}
