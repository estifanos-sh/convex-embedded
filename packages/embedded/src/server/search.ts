import { createFunctionHandle, makeFunctionReference } from "convex/server";

import type { Installation } from "./installation";
import type { Written } from "./writes";

/**
 * Where a searched collaborative text's plain copy goes (docs/laws/search.md): the application's
 * generated internal mutation (`bundler/generated.ts`), the module the bundler writes beside its
 * schema, and the row and field it writes. The component's sequencer writes the copy through its
 * handle in each batch that moves the text, so a field takes it when it starts.
 */
export class SearchCopy {
  /** The generated module's name; one dot only, so the Convex CLI deploys it. */
  static readonly MODULE = "embeddedSearch";
  static readonly #WRITE = makeFunctionReference<"mutation">(`${SearchCopy.MODULE}:write`);

  #handle: Promise<string> | undefined;

  constructor(private readonly installation: Installation) {}

  /** The copy of a field `written` starts, when a search index names it. */
  async of({ table, rowId, field, base }: Written) {
    const starts = base === undefined || base.token === "";
    if (!starts || this.installation.searched.get(table)?.has(field) !== true) return undefined;
    this.#handle ??= createFunctionHandle(SearchCopy.#WRITE);
    return { handle: await this.#handle, table, id: rowId, field };
  }
}
