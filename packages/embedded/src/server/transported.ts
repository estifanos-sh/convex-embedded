import type { Deployment } from "../../../../docs/engineering/size.yaml";

/**
 * The entry a generated transport module imports (`_embedded/transport/<module>`), apart from the
 * builders' `internal/replicated`, so an application module never loads the deployment's run of a
 * batch ({@link Deployment}).
 */
export { Runs } from "./runs";
export { Transports } from "./transports";
