import { paginationOptsValidator } from "convex/server";
import type { Infer } from "convex/values";

export const componentPaginationOptsValidator = paginationOptsValidator;

type ComponentPaginationOpts = Infer<typeof componentPaginationOptsValidator>;

export function pageOptions(options: ComponentPaginationOpts, numItems: number) {
  return {
    ...options,
    numItems,
    maximumRowsRead: options.maximumRowsRead ?? numItems + 1,
  };
}
