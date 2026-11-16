import { definePlugin, defineRule, type ESTree } from "vite-plus/lint/plugins";

const ERRORS = new Set(["Error", "TypeError", "RangeError"]);

function behaviour(property: ESTree.ObjectPropertyKind): boolean {
  return (
    property.type === "Property" &&
    (property.method ||
      property.value.type === "ArrowFunctionExpression" ||
      property.value.type === "FunctionExpression")
  );
}

function literal(node: ESTree.Expression | null): ESTree.ObjectExpression | undefined {
  if (node === null) return undefined;
  if (node.type === "ObjectExpression") return node;
  if (node.type === "TSAsExpression" || node.type === "TSSatisfiesExpression") {
    return literal(node.expression);
  }
  if (
    node.type === "CallExpression" &&
    node.callee.type === "MemberExpression" &&
    node.callee.object.type === "Identifier" &&
    node.callee.object.name === "Object" &&
    node.callee.property.type === "Identifier" &&
    node.callee.property.name === "freeze"
  ) {
    const argument = node.arguments[0];
    return argument === undefined || argument.type === "SpreadElement"
      ? undefined
      : literal(argument);
  }
  return undefined;
}

// A caller branches on a code, never on a message (`docs/spec/errors/codes.yaml`). `lib/error.ts` is the
// one place that constructs an Error; a site that must rebuild an error untyped (an application's
// own error crossing a boundary) carries `oxlint-disable-next-line shape/no-untyped-error` and
// its reason.
const untyped = defineRule({
  create(context) {
    return {
      NewExpression(node) {
        if (node.callee.type === "Identifier" && ERRORS.has(node.callee.name)) {
          context.report({
            node,
            message:
              "Shipped code throws an untyped Error; answer with a typed error and its code.",
          });
        }
      },
    };
  },
});

// Data is a record; behaviour is a class (docs/engineering/shape.yaml, Records). A PascalCase binding
// poses as a type; a camelCase map of functions (a module map, a handler table) is data keyed by
// name.
const namespace = defineRule({
  create(context) {
    return {
      "ExportNamedDeclaration > VariableDeclaration > VariableDeclarator"(
        node: ESTree.VariableDeclarator,
      ) {
        if (node.id.type !== "Identifier" || !/^[A-Z]/.test(node.id.name)) return;
        if (literal(node.init)?.properties.some(behaviour)) {
          context.report({
            node,
            message:
              "An exported object literal with methods stands in for a class or for module functions; a class of statics alone is the same namespace (`no-static-only-class`).",
          });
        }
      },
    };
  },
});

export default definePlugin({
  meta: { name: "shape" },
  rules: { "no-untyped-error": untyped, "no-namespace-object": namespace },
});
