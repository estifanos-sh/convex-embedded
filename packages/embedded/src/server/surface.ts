import type { TableNamesInDataModel } from "convex/server";

import type { EmbeddedSchema, ReachedDataModel, ReplicatedDataModel } from "../schema/define";
import type { Installation } from "./installation";
import { Replicated, type Registrar } from "./replicated";
import { Refused } from "./refused";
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
  get revisions() {
    const installation = this.#installation;
    return Object.assign(
      <Table extends TableNamesInDataModel<ReplicatedDataModel<Schema>>>(
        table: Table,
      ): Revisions<ReplicatedDataModel<Schema>, Table> => new Revisions(table, installation),
      { refused: new Refused<ReplicatedDataModel<Schema>>(installation) },
    );
  }
}
