import {
  type GenericDataModel,
  type GenericMutationCtx,
  mutationGeneric,
  type RegisteredMutation,
} from "convex/server";

import type { Inquired } from "../component/inquiry";
import { ReplicaId } from "../component/replicaid";
import { ReplicaName } from "../component/replicaname";
import { wireContractId } from "../contract/wire";
import { Denial } from "../lib/denial";
import { hostedError, replicaRefused, unmade } from "../lib/error";
import { Reader as Bytes } from "../lib/reader";
import { readEntry } from "../lib/sealed";
import { type Ask, type Asked, askedValidator, askValidator } from "../lib/write";
import { Installation } from "./installation";
import { Lineages } from "./lineage";
import type { ModuleOptions } from "./module";
import { Principal } from "./principal";
import { Roots } from "./roots";
import { Serialized } from "./serialized";
import { Session } from "./session";
import { Writer } from "./writer";
import type { Asked as AskedLaw } from "../../../../docs/spec/mutations/admission.yaml";
import type { Borne } from "../../../../docs/spec/sync/keys.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link AskedLaw} */
export class Writers {
  readonly ask: RegisteredMutation<"public", Ask, Promise<Asked>>;

  constructor({ component, analysis, contexts }: Omit<ModuleOptions, "manifest">) {
    const installation = new Installation({
      component,
      schema: new Serialized(analysis),
      contexts,
    });
    this.ask = mutationGeneric({
      get args() {
        return askValidator().fields;
      },
      get returns() {
        return askedValidator();
      },
      handler: async (ctx: Ctx, asked: Ask) => await Writers.#ask(ctx, installation, asked),
    });
  }

  static async #ask(
    this: void,
    ctx: Ctx,
    installation: Installation,
    { contract, epoch, standing, asked, retired, refused, roots, replayed }: Ask,
  ): Promise<Asked> {
    wireContractId(contract);
    if (
      ReplicaName.decode(standing.replica) === undefined ||
      (standing.kind === "partition" &&
        ReplicaId.decode(standing.root ?? standing.replica) === undefined) ||
      (retired ?? []).some((writer) => ReplicaName.decode(writer) === undefined)
    )
      throw unmade(replicaRefused());
    const principal = await Principal.open(ctx);
    const session = principal === undefined ? undefined : Session.decode(principal.identity);
    const carried =
      roots === undefined ? {} : await Writers.#roots(ctx, installation, roots, principal);
    const inquired: Inquired = {
      standing,
      caller: {
        kind: "read",
        ...(principal === undefined ? {} : { identity: principal.key }),
        ...(session === undefined ? {} : { session }),
      },
      epoch: epoch ?? null,
      asked,
      ...(retired === undefined ? {} : { retired }),
      ...(refused === undefined
        ? {}
        : {
            refused: refused.map(({ error, ...record }) => ({
              ...record,
              error: Denial.encode(error),
            })),
          }),
      ...(replayed === undefined ? {} : { replayed }),
      ...carried,
    };
    return await ctx.runMutation(installation.component.writes.ask, inquired);
  }

  /** {@link Borne} */
  static async #roots(
    this: void,
    ctx: Ctx,
    installation: Installation,
    roots: NonNullable<Ask["roots"]>,
    principal: Principal | undefined,
  ): Promise<Pick<Inquired, "roots" | "stood">> {
    if (principal === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
    const writer = new Writer(ctx, installation);
    const named = roots.flatMap(({ entries: [first] }) => {
      if (first === undefined) return [];
      const { op } = readEntry(new Bytes(new Uint8Array(first))).body;
      return op.op === "root" && op.name.kind === "row"
        ? [{ table: op.name.table, id: op.name.row }]
        : [];
    });
    // An ask names refused records, whose signed roots may still name rows by minted ids.
    const lineages = new Lineages(ctx, installation, {
      get: async (table, id) => await writer.stored(table, id),
    });
    await lineages.find(
      named.map(({ id }) => id),
      "",
    );
    const stood = await new Roots(ctx.db).stood(
      installation,
      {
        id: (table, row) => writer.normalizeId(table, lineages.spelled(row) ?? row),
        get: async (table, id) => await writer.stored(table, id),
      },
      principal.name,
      {
        calls: roots,
        inserted: named.map(({ table, id }) => ({ table, id: lineages.spelled(id) ?? id })),
      },
    );
    return { roots: roots.map((call) => ({ principal: principal.name, ...call })), stood };
  }
}
