import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  MutationBuilder,
  QueryBuilder,
  RegisteredMutation,
  RegisteredQuery,
} from "convex/server";
import { asObjectValidator } from "convex/values";

import { declaredKinds, describedSealed, redactedFields, sealedAudiences } from "../../schema/meta";
import { callable } from "../declared";
import type { Installation } from "../installation";
import type { MutationDefinition } from "../write";
import type { QueryDefinition } from "../query";
import type { Registrar } from "../replicated";

type QueryHandler = (
  ctx: GenericQueryCtx<GenericDataModel>,
  args: Record<string, unknown>,
) => unknown;
type MutationHandler = (
  ctx: GenericMutationCtx<GenericDataModel>,
  args: Record<string, unknown>,
) => unknown;

export class Device implements Registrar {
  query<Visibility extends FunctionVisibility, Ctx>(
    base: QueryBuilder<GenericDataModel, Visibility>,
    _installation: Installation,
    definition: QueryDefinition<Ctx>,
  ): RegisteredQuery<Visibility, never, unknown> {
    const handler: QueryHandler = callable(definition.handler);
    const registered = base({
      ...(definition.args ? { args: definition.args } : {}),
      ...(definition.returns === undefined ? {} : { returns: definition.returns }),
      handler,
    });
    return Object.assign(registered, {
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "replicated" as const,
    });
  }

  mutation<Visibility extends FunctionVisibility, Ctx>(
    base: MutationBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: MutationDefinition<Ctx>,
  ): RegisteredMutation<Visibility, never, unknown> {
    const handler: MutationHandler = callable(definition.handler);
    const args = definition.args ? asObjectValidator(definition.args) : undefined;
    const registered = base({
      get args() {
        if (args?.kind !== "object") return definition.args || undefined;
        sealedAudiences(args.fields, installation.audienced);
        return redactedFields(args.fields);
      },
      ...(definition.returns === undefined ? {} : { returns: definition.returns }),
      handler,
    });
    const described = Object.assign(registered, {
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "replicated" as const,
    });
    return Object.defineProperties(described, {
      __embeddedDeclared: {
        get: () => (args?.kind === "object" ? declaredKinds(args.fields) : {}),
      },
      __embeddedSealed: {
        get: () => describedSealed(args?.kind === "object" ? args.fields : {}),
      },
    });
  }
}
