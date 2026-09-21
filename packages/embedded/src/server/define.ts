import type { TableNamesInDataModel } from "convex/server";

import type { FunctionManifest } from "./query";
import { installation, type EmbeddedComponent } from "./installation";
import type {
  EmbeddedSchemaDefinition,
  ReplicatedDataModel,
  ServerDataModel,
} from "../schema/define";
import { Pull } from "./pull";
import { Push } from "./push";
import { Remote } from "./remote";
import { Replicated } from "./replicated";
import { Revisions } from "./revisions";
import { Upload } from "./upload";

/**
 * Application bindings required to expose an embedded Convex surface.
 *
 * @typeParam Schema The placement-aware schema used by the app.
 * @remarks
 * `manifest` restricts device execution to functions discovered by the bundler.
 */
export type DefineEmbeddedOptions<Schema extends EmbeddedSchemaDefinition> = {
  component: EmbeddedComponent;
  manifest?: FunctionManifest;
  schema: Schema;
};

/**
 * Server builders and transport functions derived from an embedded schema.
 *
 * @typeParam Schema The schema supplied to {@link defineEmbedded}.
 * @remarks
 * Use `replicated` for functions that can execute on a device and `remote` for
 * hosted-only functions.
 */
export type DefinedEmbedded<Schema extends EmbeddedSchemaDefinition> = {
  replicated: Replicated<ReplicatedDataModel<Schema>>;
  remote: Remote<ServerDataModel<Schema>>;
  pull: Pull["query"];
  push: Push["mutation"];
  upload: Upload["mutation"];
  revisions: <Table extends TableNamesInDataModel<ServerDataModel<Schema>>>(
    table: Table,
  ) => Revisions<ServerDataModel<Schema>, Table>;
};

/**
 * Creates the replicated, remote, and synchronization functions for an embedded app.
 *
 * @typeParam Schema The placement-aware application schema.
 * @param options Component, schema, and optional function manifest bindings.
 * @returns Builders for application functions plus the pull, push, and upload endpoints.
 * @example
 * ```ts
 * const embedded = defineEmbedded({ component, schema, manifest });
 * export const { pull, push, replicated, remote } = embedded;
 * ```
 */
export function defineEmbedded<Schema extends EmbeddedSchemaDefinition>(
  options: DefineEmbeddedOptions<Schema>,
): DefinedEmbedded<Schema> {
  const installed = installation(options.component, options.schema, options.manifest);
  const remote = new Remote<ServerDataModel<Schema>>();
  return {
    replicated: new Replicated(installed),
    remote,
    pull: new Pull(installed).query,
    push: new Push(installed).mutation,
    upload: new Upload().mutation,
    revisions: (table) => new Revisions(remote, installed.component, table),
  };
}
