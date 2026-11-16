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
