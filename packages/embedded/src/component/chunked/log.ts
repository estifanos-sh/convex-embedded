/** {@link Hold}  */
import type { Id } from "../server";
import type { Fields, Patch, Receipted, Store } from "./store";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Hold} */
export interface Marks {
  readonly writer: string;
  readonly forget: readonly Id<"chunkMarkers">[];
  readonly deployed?: number;
  /** {@link Hold}  */
  readonly logged?: number;
}

/** {@link Hold} */
export type Logged = Pick<Fields<"admissions">, "deployed" | "logged">;

/** {@link Hold} */
export interface Admitted<R extends Logged> extends Receipted {
  admitted(writer: string): Promise<R | null>;
  owe(writer: string, row: R | null, held: Patch<"admissions">): Promise<void>;
}

export class Log<R extends Logged> {
  constructor(
    private readonly store: Store,
    private readonly admissions: Admitted<R>,
  ) {}

  /** {@link Hold} */
  async mark({ writer, forget, deployed, logged }: Marks): Promise<void> {
    for (const id of forget) {
      const marker = await this.store.marker(id);
      if (marker !== null && marker.writer === writer) await this.store.delete("chunkMarkers", id);
    }
    if (deployed === undefined && logged === undefined) return;
    const admission = await this.admissions.admitted(writer);
    const held = {
      ...(deployed === undefined ? {} : { deployed }),
      ...(logged === undefined ? {} : { logged }),
    };
    if (
      admission === null ||
      (held.deployed !== undefined && admission.deployed !== held.deployed) ||
      (held.logged !== undefined && admission.logged !== held.logged)
    )
      await this.admissions.owe(writer, admission, held);
  }
}
