import { declarationClosure } from "../testkit/declarations";
import ts from "typescript";
import { describe, expect, test } from "vitest";

const ROOT_FIELD_SURFACE = [
  "DocHandle",
  "TextHandle",
  "CountHandle",
  "SetHandle",
  "DocStatus",
  "DocOptions",
  "TextOptions",
  "CountOptions",
  "SetOptions",
  "PlanToken",
  "PlanContainer",
  "PlanTarget",
  "PlanScalar",
  "PlanTextAnchor",
  "PlanPlacementAnchor",
  "PlanValue",
  "PlanResult",
  "ResolvePlanResult",
  "PlanGroup",
  "FieldStatus",
] as const;

const ROOT_HANDLE_EXPORTS = [
  "DocHandle",
  "TextHandle",
  "CountHandle",
  "SetHandle",
  "DocStatus",
  "DocOptions",
  "TextOptions",
  "CountOptions",
  "SetOptions",
] as const;

const CONNECTION_SURFACE = [
  "ConvexEmbeddedClient",
  "ConvexEmbeddedClientOptions",
  "EmbeddedSchema",
  "Watch",
  "EmbeddedConnectionState",
  "EmbeddedLocalConnectionState",
  "EmbeddedReplicationConnectionState",
  "EmbeddedConnectionError",
  "EmbeddedConnectionErrorCode",
  "EmbeddedSpan",
  "EmbeddedSpanEvent",
  "EmbeddedSpanAttributes",
  "OpenTelemetry",
  "EmbeddedErrorCode",
  "EmbeddedSettlementCode",
  "EmbeddedError",
  "embeddedError",
] as const;

const UPLOAD_SURFACE = [
  "ConvexEmbeddedUploadFetch",
  "ConvexEmbeddedUploadFetchOptions",
  "UploadFetch",
] as const;

const BINDING_SURFACE = [
  "Identity",
  "GroupId",
  "OperationId",
  "NodeId",
  "ElementId",
  "Position",
  "ContainerRef",
  "FieldValue",
  "ScalarSelector",
  "ScalarId",
  "PaginationOpts",
  "Page",
  "MapEntry",
  "RegisterEntry",
  "SequenceEntry",
  "RegisterHandle",
  "SequenceHandle",
  "ChangedContainer",
  "ChangeOrigin",
  "MaterializedChange",
  "TreeEntry",
  "MapHandle",
  "TextMarkHandle",
  "TreeHandle",
  "ContainerHandle",
] as const;

const SCHEMA_SURFACE = [
  "defineEmbeddedSchema",
  "replicatedTable",
  "localTable",
  "EmbeddedSchema",
  "EmbeddedTableDefinition",
  "EmbeddedTableValidator",
  "LocalTableDefinition",
  "ServerDataModel",
  "ReplicatedDataModel",
  "DeviceDataModel",
] as const;

const SURFACES = {
  "browser.d.mts": [
    ...ROOT_HANDLE_EXPORTS,
    ...BINDING_SURFACE,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
  ],
  "node.d.mts": [
    ...ROOT_HANDLE_EXPORTS,
    ...BINDING_SURFACE,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
  ],
  "bun.d.mts": [
    ...ROOT_HANDLE_EXPORTS,
    ...BINDING_SURFACE,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
  ],
  "expo/index.d.mts": [...ROOT_FIELD_SURFACE, ...BINDING_SURFACE, ...CONNECTION_SURFACE],
  "schema.d.mts": SCHEMA_SURFACE,
  "server.d.mts": [
    "DefineEmbeddedOptions",
    "Embedded",
    "defineEmbedded",
    "DocFieldCapability",
    "TextFieldCapability",
    "CountFieldCapability",
    "SetFieldCapability",
    "docField",
    "textField",
    "countField",
    "setField",
  ],
  "local.d.mts": [
    "LocalQueryCtx",
    "LocalMutationCtx",
    "LocalActionCtx",
    "LocalFunction",
    "LocalQuery",
    "LocalMutation",
    "LocalAction",
    "LocalFunctionArgs",
    "LocalFunctionReturns",
    "LocalBuilder",
    "Local",
  ],
  "metro.d.mts": ["ConvexEmbeddedMetroOptions", "withConvexEmbedded"],
  "unplugin.d.mts": [
    "ConvexEmbeddedPluginOptions",
    "ConvexEmbeddedUnplugin",
    "convexEmbeddedUnplugin",
  ],
  "vite.d.mts": ["ConvexEmbeddedPluginOptions", "convexEmbedded"],
  "values.d.mts": ["EmbeddedValue", "e"],
  "text.d.mts": ["TextFieldOptions", "TextField"],
  "devtools/index.d.mts": ["EmbeddedDevtoolsOptions", "EmbeddedDevtools"],
  "devtools/testing.d.mts": ["DevtoolsSource"],
  "bundler.d.mts": [
    "ProjectInput",
    "Project",
    "EmbeddedModuleDiagnostic",
    "Bundle",
    "FunctionPlacement",
    "EmbeddedFunctionKind",
    "EmbeddedFunctionVisibility",
    "EmbeddedFunctionManifestEntry",
    "EmbeddedFunctionManifest",
    "LocalExportDescriptor",
    "LocalSetupDescriptor",
    "AppArtifactModule",
    "AppArtifact",
    "EmbeddedGeneratedSchema",
    "EmbeddedGeneratedIdentity",
    "EmbeddedSchemaAnalysis",
  ],
} as const;

const ENTRYPOINT_EXPORTS = {
  "browser.d.mts": [
    "ConvexEmbeddedClient",
    "EmbeddedError",
    "embeddedError",
    "EmbeddedErrorCode",
    "EmbeddedSettlementCode",
    ...ROOT_HANDLE_EXPORTS,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
    "PlanContainer",
    "PlanGroup",
    "PlanPlacementAnchor",
    "PlanScalar",
    "PlanTarget",
    "PlanTextAnchor",
    "PlanToken",
  ],
  "node.d.mts": [
    "ConvexEmbeddedClient",
    "EmbeddedError",
    "embeddedError",
    "EmbeddedErrorCode",
    "EmbeddedSettlementCode",
    "ConvexModules",
    "ConvexLocalModules",
    ...ROOT_HANDLE_EXPORTS,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
    "PlanContainer",
    "PlanGroup",
    "PlanPlacementAnchor",
    "PlanScalar",
    "PlanTarget",
    "PlanTextAnchor",
    "PlanToken",
  ],
  "bun.d.mts": [
    "ConvexEmbeddedClient",
    "EmbeddedError",
    "embeddedError",
    "EmbeddedErrorCode",
    "EmbeddedSettlementCode",
    "ConvexModules",
    "ConvexLocalModules",
    ...ROOT_HANDLE_EXPORTS,
    ...CONNECTION_SURFACE,
    ...UPLOAD_SURFACE,
    "PlanContainer",
    "PlanGroup",
    "PlanPlacementAnchor",
    "PlanScalar",
    "PlanTarget",
    "PlanTextAnchor",
    "PlanToken",
  ],
  "expo/index.d.mts": [
    "ConvexEmbeddedClient",
    "EmbeddedError",
    "embeddedError",
    "EmbeddedErrorCode",
    "EmbeddedSettlementCode",
    ...ROOT_HANDLE_EXPORTS,
    ...CONNECTION_SURFACE,
    "PlanContainer",
    "PlanGroup",
    "PlanPlacementAnchor",
    "PlanScalar",
    "PlanTarget",
    "PlanTextAnchor",
    "PlanToken",
  ],
  "schema.d.mts": SCHEMA_SURFACE,
  "server.d.mts": [
    "DefineEmbeddedOptions",
    "Embedded",
    "defineEmbedded",
    "DocFieldCapability",
    "TextFieldCapability",
    "CountFieldCapability",
    "SetFieldCapability",
    "docField",
    "textField",
    "countField",
    "setField",
  ],
  "metro.d.mts": ["ConvexEmbeddedMetroOptions", "withConvexEmbedded"],
  "unplugin.d.mts": [
    "ConvexEmbeddedPluginOptions",
    "ConvexEmbeddedUnplugin",
    "convexEmbeddedUnplugin",
  ],
  "vite.d.mts": ["ConvexEmbeddedPluginOptions", "convexEmbedded"],
  "values.d.mts": ["EmbeddedValue", "e"],
  "text.d.mts": ["TextFieldOptions", "TextField"],
  "devtools/index.d.mts": ["EmbeddedDevtoolsOptions", "EmbeddedDevtools"],
  "devtools/testing.d.mts": ["DevtoolsSource"],
  "bundler.d.mts": [
    "ProjectInput",
    "Project",
    "EmbeddedModuleDiagnostic",
    "Bundle",
    "FunctionPlacement",
    "EmbeddedFunctionKind",
    "EmbeddedFunctionVisibility",
    "EmbeddedFunctionManifestEntry",
    "EmbeddedFunctionManifest",
    "LocalExportDescriptor",
    "LocalSetupDescriptor",
    "AppArtifactModule",
    "AppArtifact",
    "EmbeddedGeneratedSchema",
    "EmbeddedGeneratedIdentity",
    "EmbeddedSchemaAnalysis",
  ],
} as const;

const CLIENT_OPERATIONS = [
  "doc",
  "text",
  "count",
  "set",
  "open",
  "query",
  "mutation",
  "action",
  "watch",
  "close",
] as const;

const CLIENT_METHODS: Record<string, Record<string, readonly string[]>> = {
  "devtools/index.d.mts": { EmbeddedDevtools: ["open"] },
  "browser.d.mts": { EmbeddedClient: CLIENT_OPERATIONS },
  "node.d.mts": { EmbeddedClient: CLIENT_OPERATIONS },
  "bun.d.mts": { EmbeddedClient: CLIENT_OPERATIONS },
  "expo/index.d.mts": { EmbeddedClient: CLIENT_OPERATIONS },
};

function declarationName(statement: ts.Statement): string | undefined {
  if (
    ts.isClassDeclaration(statement) ||
    ts.isFunctionDeclaration(statement) ||
    ts.isInterfaceDeclaration(statement) ||
    ts.isTypeAliasDeclaration(statement)
  )
    return statement.name?.text;
  if (!ts.isVariableStatement(statement)) return undefined;
  const declaration = statement.declarationList.declarations[0];
  return declaration !== undefined && ts.isIdentifier(declaration.name)
    ? declaration.name.text
    : undefined;
}

function leadingJsdoc(source: ts.SourceFile, declaration: ts.Node): string | undefined {
  const prefix = source.text.slice(declaration.getFullStart(), declaration.getStart());
  return prefix.match(/\/\*\*[\s\S]*?\*\/\s*$/)?.[0];
}

function directExports(source: ts.SourceFile): ReadonlySet<string> {
  const names = new Set<string>();
  for (const statement of source.statements) {
    if (ts.isExportDeclaration(statement)) {
      if (statement.exportClause && ts.isNamedExports(statement.exportClause)) {
        for (const element of statement.exportClause.elements) names.add(element.name.text);
      }
      continue;
    }
    if (!ts.canHaveModifiers(statement)) continue;
    if (
      !ts.getModifiers(statement)?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword)
    )
      continue;
    const name = declarationName(statement);
    if (name !== undefined) names.add(name);
  }
  return names;
}

function classMemberName(member: ts.ClassElement): string | undefined {
  if (!ts.isMethodDeclaration(member) || !member.name || !ts.isIdentifier(member.name))
    return undefined;
  return member.name.text;
}

describe("published declaration JSDoc", () => {
  for (const [entry, names] of Object.entries(ENTRYPOINT_EXPORTS)) {
    test(`${entry} directly exports its declared consumer surface`, () => {
      const [entryDeclaration] = declarationClosure(entry);
      expect(entryDeclaration, `${entry} declaration must exist`).toBeDefined();
      const exported = directExports(entryDeclaration!);
      for (const name of names) {
        expect(exported, `${entry} must directly export ${name}`).toContain(name);
      }
    });
  }

  for (const [entry, classes] of Object.entries(CLIENT_METHODS)) {
    test(`${entry} documents every client operation`, () => {
      const declarations = declarationClosure(entry);
      for (const [className, methods] of Object.entries(classes)) {
        const declaration = declarations
          .flatMap((source) => source.statements.map((statement) => ({ source, statement })))
          .find(
            ({ statement }) =>
              ts.isClassDeclaration(statement) && statement.name?.text === className,
          );
        expect(
          declaration,
          `${className} must remain in ${entry}'s declaration closure`,
        ).toBeDefined();
        const classDeclaration = declaration!.statement as ts.ClassDeclaration;
        for (const methodName of methods) {
          const method = classDeclaration.members.find(
            (member) => classMemberName(member) === methodName,
          );
          expect(method, `${className}.${methodName} must remain public`).toBeDefined();
          expect(
            leadingJsdoc(declaration!.source, method!),
            `${className}.${methodName} must retain emitted JSDoc`,
          ).toBeDefined();
        }
      }
    });
  }

  for (const [entry, names] of Object.entries(SURFACES)) {
    test(`${entry} preserves JSDoc for its owned consumer surface`, () => {
      const declarations = declarationClosure(entry);
      for (const name of names) {
        const match = declarations
          .flatMap((source) => source.statements.map((statement) => ({ source, statement })))
          .find(({ statement }) => declarationName(statement) === name);
        expect(match, `${name} must remain in ${entry}'s declaration closure`).toBeDefined();
        const documentation = leadingJsdoc(match!.source, match!.statement);
        expect(documentation, `${name} must retain emitted JSDoc`).toBeDefined();
      }
    });
  }
});
