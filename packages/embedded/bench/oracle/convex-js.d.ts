/** convex-js's builders as `bench/oracle/builders.ts` calls them, aliased by `oracle.config.ts`. */
declare module "convex-js/index_range" {
  interface Built {
    eq(field: string, value: unknown): Built;
    gte(field: string, value: unknown): Built;
    export(): unknown;
  }
  export const IndexRangeBuilderImpl: { readonly new: () => Built };
}

declare module "convex-js/search_filter" {
  interface Built {
    search(field: string, query: string): Built;
    eq(field: string, value: unknown): Built;
    export(): unknown;
  }
  export const SearchFilterBuilderImpl: { readonly new: () => Built };
}

declare module "convex-js/filter" {
  interface Built {
    readonly _isExpression: undefined;
  }
  export const filterBuilderImpl: {
    eq(left: unknown, right: unknown): Built;
    lt(left: unknown, right: unknown): Built;
    not(operand: unknown): Built;
    and(...operands: unknown[]): Built;
    field(fieldPath: string): Built;
  };
  export function serializeExpression(expression: unknown): unknown;
}
