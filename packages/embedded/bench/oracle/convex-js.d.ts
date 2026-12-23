/** convex-js's internals as the bench calls them, aliased by `oracle.config.ts`. */
declare module "convex-js/index_range" {
  interface Built {
    eq(field: string, value: unknown): Built;
    gte(field: string, value: unknown): Built;
    export(): unknown;
  }
  export const IndexRangeBuilderImpl: { readonly new: () => Built };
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

declare module "convex-js/value" {
  export function patchValueToJson(value: unknown): unknown;
}
