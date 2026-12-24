import type { Returned } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Returned} */
export class Intact {
  constructor(
    readonly table: string,
    readonly rowId: string,
    readonly fields: Readonly<Record<string, unknown>>,
  ) {}
}
