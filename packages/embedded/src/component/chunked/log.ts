/** {@link Hold}  */
import type { Fields, Patch, Receipted } from "./store";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Hold} */
export interface Marks {
  readonly writer: string;
  readonly deployed: number;
}

/** {@link Hold} */
export type Logged = Pick<Fields<"admissions">, "deployed">;

/** {@link Hold} */
export interface Admitted<R extends Logged> extends Receipted {
  admitted(writer: string): Promise<R | null>;
  owe(writer: string, row: R | null, held: Patch<"admissions">): Promise<void>;
}

export class Log<R extends Logged> {
  constructor(private readonly admissions: Admitted<R>) {}

  /** {@link Hold} */
  async mark({ writer, deployed }: Marks): Promise<void> {
    const admission = await this.admissions.admitted(writer);
    if (admission?.deployed !== deployed)
      await this.admissions.owe(writer, admission, { deployed });
  }
}
