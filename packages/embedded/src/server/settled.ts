import type { Deployment } from "../../../../docs/engineering/size.yaml";

/**
 * The entry the generated `_embedded/transport/_settle` imports, apart from the builders'
 * `internal/replicated`, so the settle loads only what a fold runs ({@link Deployment}).
 */
export { Settle } from "./settle";
/** @public The type of the generated settle transport's `settled.folds`, which its declarations name. */
export type { Folds } from "./folds";
