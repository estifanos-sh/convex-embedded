import type { TableNamesInDataModel } from "convex/server";

import type { EmbeddedSchema, ReachedDataModel, ReplicatedDataModel } from "../schema/define";
import type { Installation } from "./installation";
import { Replicated, type Registrar } from "./replicated";
import { Revisions } from "./revisions";
import type { Helpers } from "../../../../docs/spec/mutations/revisions.yaml";

export class Surface<Schema extends EmbeddedSchema = EmbeddedSchema> {
  readonly #installation: Installation;
  readonly replicated: Replicated<ReplicatedDataModel<Schema>, ReachedDataModel<Schema>>;

  constructor(installation: Installation, registrar: Registrar) {
    this.#installation = installation;
    this.replicated = new Replicated(installation, registrar);
  }

  /** {@link Helpers} */
  readonly revisions = <Table extends TableNamesInDataModel<ReplicatedDataModel<Schema>>>(
    table: Table,
  ): Revisions<ReplicatedDataModel<Schema>, Table> => new Revisions(table, this.#installation);
}
