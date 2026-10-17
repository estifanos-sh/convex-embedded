import type {
  FunctionVisibility,
  GenericDataModel,
  MutationBuilder,
  QueryBuilder,
  RegisteredMutation,
  RegisteredQuery,
} from "convex/server";

import type { Installation } from "./installation";
import { replicatedMutation, type MutationDefinition } from "./mutation";
import { replicatedQuery, type QueryDefinition } from "./query";
import type { Registrar } from "./replicated";

/** The deployment's registration: the hosted function that also runs a device's record or page. */
export class Deployment implements Registrar {
  query<Visibility extends FunctionVisibility, Ctx>(
    base: QueryBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: QueryDefinition<Ctx>,
  ): RegisteredQuery<Visibility, never, unknown> {
    return replicatedQuery(base, installation, definition);
  }

  mutation<Visibility extends FunctionVisibility, Ctx>(
    base: MutationBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: MutationDefinition<Ctx>,
  ): RegisteredMutation<Visibility, never, unknown> {
    return replicatedMutation(base, installation, definition);
  }
}
