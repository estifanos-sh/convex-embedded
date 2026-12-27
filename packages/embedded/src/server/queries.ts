import type {
  FunctionVisibility,
  GenericDataModel,
  QueryBuilder,
  RegisteredQuery,
} from "convex/server";

import { EmbeddedDefinitionError } from "../lib/error";
import type { EmbeddedSchema } from "../schema/define";
import type { Installation } from "./installation";
import { Mounted, type ModuleOptions } from "./mounted";
import { replicatedQuery, type QueryDefinition } from "./query";
import type { Registrar } from "./replicated";

export type { ModuleOptions, MutationCtxOf, Placed, QueryCtxOf } from "./mounted";

class Queries implements Registrar {
  query<Visibility extends FunctionVisibility, Ctx>(
    base: QueryBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: QueryDefinition<Ctx>,
  ): RegisteredQuery<Visibility, never, unknown> {
    return replicatedQuery(base, installation, definition);
  }

  mutation(): never {
    throw new EmbeddedDefinitionError(
      "This module's builders were generated for queries alone and it now declares a mutation: run the Convex Embedded bundler before deploying.",
    );
  }
}

/** A replicated module that declares queries alone, loading no write path. */
class QueryModule<Schema extends EmbeddedSchema = EmbeddedSchema> extends Mounted<Schema> {
  constructor(options: ModuleOptions) {
    super(options, new Queries());
  }
}

export { QueryModule as Module };
