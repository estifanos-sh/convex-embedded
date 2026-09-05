export { createTextField } from "./crdt/text";
export type { TextFieldOptions, TextFieldWriter } from "./crdt/text";

/**
 * Minimal splice turning `before` into `after`: a code-point prefix/suffix diff reported in the
 * UTF-16 `index`/`delete` units the engine's `text.splice` expects. Undefined when the strings match.
 */
