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

import { declaredKinds, describedSealed, redactedFields, sealedArguments } from "../../schema/meta";
import type { Installation } from "../installation";
import type { MutationDefinition } from "../mutation";
import { SealedArgs } from "../sealed";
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

/**
 * A device's registration: the function as the application defined it, which the device runtime
 * runs. The deployment's registration (`Deployment`) checks the definition when the bundler
 * evaluates the application, and its run of a record or page never ships to a device. Its
 * validators stay as declared: Convex's `exportArgs` builds their JSON when the pack compiler
 * records the functions, and a device never asks.
 */
export class Device implements Registrar {
  query<Visibility extends FunctionVisibility, Ctx>(
    base: QueryBuilder<GenericDataModel, Visibility>,
    _installation: Installation,
    definition: QueryDefinition<Ctx>,
  ): RegisteredQuery<Visibility, never, unknown> {
    // The overload typed the handler's context by the application's data model.
    const handler = definition.handler as QueryHandler;
    const registered = base({
      args: definition.args ?? {},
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
    _installation: Installation,
    definition: MutationDefinition<Ctx>,
  ): RegisteredMutation<Visibility, never, unknown> {
    // The overload typed the handler's context by the application's data model.
    const handler = definition.handler as MutationHandler;
    const args = asObjectValidator(definition.args ?? {});
    const sealed = args.kind === "object" ? new SealedArgs(args.fields) : undefined;
    const registered = base({
      get args() {
        return args.kind === "object" ? redactedFields(args.fields) : (definition.args ?? {});
      },
      ...(definition.returns === undefined ? {} : { returns: definition.returns }),
      handler,
    });
    const described = Object.assign(registered, {
      __embeddedHandler:
        sealed === undefined
          ? definition.handler
          : (ctx: Parameters<MutationHandler>[0], authored: Record<string, unknown>) => {
              sealed.ensure(authored);
              return handler(ctx, authored);
            },
      __embeddedPlacement: "replicated" as const,
    });
    return Object.defineProperties(described, {
      __embeddedDeclared: {
        get: () => (args.kind === "object" ? declaredKinds(args.fields) : {}),
      },
      __embeddedSealed: {
        get: () => describedSealed(args.kind === "object" ? sealedArguments(args.fields) : {}),
      },
    });
  }
}
