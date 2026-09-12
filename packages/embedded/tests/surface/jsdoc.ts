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
  "ConvexEmbeddedSchema",
  "Watch",
  "EmbeddedConnectionState",
  "EmbeddedLocalConnectionState",
  "EmbeddedReplicationConnectionState",
  "EmbeddedConnectionError",
  "EmbeddedConnectionErrorCode",
  "EmbeddedMutationCause",
  "EmbeddedMutationSettlement",
  "EmbeddedRetainedRevision",
  "EmbeddedErrorCode",
  "EmbeddedSettlementCode",
  "EmbeddedError",
  "isEmbeddedError",
] as const;

const UPLOAD_SURFACE = [
  "EMBEDDED_UPLOAD_PATH",
  "ConvexEmbeddedUploadFetch",
  "ConvexEmbeddedUploadFetchOptions",
  "createConvexEmbeddedUploadFetch",
] as const;

const BINDING_SURFACE = [
  "Identity",
  "GroupId",
  "OperationId",
  "NodeId",
  "ElementId",
  "Epoch",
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
  "GroupRejectionCode",
  "Refusal",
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
  "EmbeddedSchemaDefinition",
  "EmbeddedTableDefinition",
  "EmbeddedTableValidator",
  "LocalTableDefinition",
  "ServerModel",
  "ServerDataModel",
  "ReplicatedDataModel",
  "DeviceModel",
  "DeviceDataModel",
  "WireModel",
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
    "DefinedEmbedded",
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
    "LocalQueryBuilder",
    "LocalMutationBuilder",
    "LocalActionBuilder",
    "LocalBuilders",
  ],
  "metro.d.mts": ["ConvexEmbeddedMetroOptions", "withConvexEmbedded"],
  "unplugin.d.mts": [
    "ConvexEmbeddedPluginOptions",
    "ConvexEmbeddedUnplugin",
    "convexEmbeddedUnplugin",
  ],
  "vite.d.mts": ["ConvexEmbeddedPluginOptions", "convexEmbedded"],
  "values.d.mts": ["EmbeddedValue", "e"],
  "text.d.mts": ["TextFieldOptions", "TextFieldWriter", "createTextField"],
  "devtools/index.d.mts": [
    "EMBEDDED_DEVTOOLS_SINK_PATH",
    "MountEmbeddedDevtoolsOptions",
    "MountedEmbeddedDevtools",
    "EmbeddedDevtoolsSource",
    "EmbeddedDevtoolsSinkOptions",
    "StartedEmbeddedDevtoolsSink",
    "createEmbeddedDevtoolsSource",
    "startEmbeddedDevtoolsSink",
    "mountEmbeddedDevtools",
  ],
  "devtools/testing.d.mts": ["subscribeToDevtoolsDiagnostics"],
  "devtools/vite.d.mts": [
    "EmbeddedDevtoolsVitePlugin",
    "EmbeddedDevtoolsVitePlugins",
    "EmbeddedDevtoolsSinkFileOptions",
    "embeddedDevtools",
  ],
  "bundler.d.mts": [
    "EmbeddedBundleInput",
    "GenerateEmbeddedResult",
    "EmbeddedModuleDiagnostic",
    "EmbeddedBundleResult",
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
    "createEmbeddedBundle",
    "generateEmbedded",
    "renderEmbeddedGenerated",
    "analyzeEmbeddedSchema",
    "EmbeddedSchemaAnalysis",
  ],
} as const;

const SEMANTIC_SURFACES = {
  "server.d.mts": {
    DefineEmbeddedOptions: ["@typeParam", "@remarks"],
    DefinedEmbedded: ["@typeParam", "@remarks"],
    defineEmbedded: ["@param", "@returns", "@example"],
    docField: ["@typeParam", "@param", "@returns"],
    textField: ["@param", "@returns"],
    countField: ["@param", "@returns"],
    setField: ["@typeParam", "@param", "@returns"],
  },
  "local.d.mts": {
    LocalFunction: ["@typeParam", "@remarks"],
    LocalQueryBuilder: ["@typeParam", "@returns"],
    LocalMutationBuilder: ["@typeParam", "@returns"],
    LocalActionBuilder: ["@typeParam", "@returns"],
  },
  "unplugin.d.mts": {
    ConvexEmbeddedPluginOptions: ["@remarks"],
    convexEmbeddedUnplugin: ["@returns"],
  },
  "vite.d.mts": {
    convexEmbedded: ["@param", "@returns", "@remarks"],
  },
  "devtools/testing.d.mts": {
    subscribeToDevtoolsDiagnostics: ["@param", "@returns", "@remarks"],
  },
  "devtools/vite.d.mts": {
    EmbeddedDevtoolsVitePlugin: ["@remarks"],
    EmbeddedDevtoolsSinkFileOptions: ["@remarks"],
    embeddedDevtools: ["@param", "@returns", "@remarks"],
  },
  "metro.d.mts": {
    ConvexEmbeddedMetroOptions: ["@remarks"],
    withConvexEmbedded: ["@typeParam", "@param", "@returns", "@throws"],
  },
  "browser.d.mts": {
    DocHandle: ["@typeParam", "@remarks"],
    TextHandle: ["@remarks"],
    CountHandle: ["@remarks"],
    SetHandle: ["@typeParam", "@remarks"],
    DocStatus: ["@remarks"],
    DocOptions: ["@typeParam", "@remarks"],
    TextOptions: ["@typeParam", "@remarks"],
    CountOptions: ["@typeParam", "@remarks"],
    SetOptions: ["@typeParam", "@remarks"],
    PlanToken: ["@remarks"],
    PlanContainer: ["@typeParam", "@remarks"],
    PlanTarget: ["@typeParam", "@remarks"],
    PlanScalar: ["@remarks"],
    PlanTextAnchor: ["@remarks"],
    PlanPlacementAnchor: ["@remarks"],
    PlanValue: ["@remarks"],
    PlanResult: ["@remarks"],
    ResolvePlanResult: ["@typeParam", "@remarks"],
    PlanGroup: ["@typeParam", "@remarks"],
    ConvexEmbeddedClientOptions: ["@remarks"],
    ConvexEmbeddedClient: ["@remarks"],
    Watch: ["@typeParam"],
    EmbeddedConnectionState: ["@remarks"],
    EmbeddedConnectionError: ["@remarks"],
    EmbeddedErrorCode: ["machine-readable"],
    EmbeddedSettlementCode: ["authoritative"],
    EMBEDDED_ERROR_CODES: ["@remarks"],
    EMBEDDED_SETTLEMENT_CODES: ["@remarks"],
    EmbeddedError: ["@remarks"],
    isEmbeddedError: ["@param", "@returns"],
    ConvexEmbeddedUploadFetch: ["@remarks"],
    ConvexEmbeddedUploadFetchOptions: ["@remarks"],
    createConvexEmbeddedUploadFetch: ["@param", "@returns"],
  },
  "expo/index.d.mts": {
    DocHandle: ["@typeParam", "@remarks"],
    TextHandle: ["@remarks"],
    CountHandle: ["@remarks"],
    SetHandle: ["@typeParam", "@remarks"],
    DocStatus: ["@remarks"],
    ConvexEmbeddedClientOptions: ["@remarks"],
    ConvexEmbeddedClient: ["@remarks"],
  },
  "node.d.mts": {
    ConvexEmbeddedClientOptions: ["@remarks"],
    ConvexEmbeddedClient: ["@remarks"],
  },
  "bun.d.mts": {
    ConvexEmbeddedClientOptions: ["@remarks"],
    ConvexEmbeddedClient: ["@remarks"],
  },
  "schema.d.mts": {
    defineEmbeddedSchema: ["@typeParam", "@param", "@returns"],
    replicatedTable: ["@typeParam", "@param", "@returns"],
    localTable: ["@typeParam", "@param", "@returns"],
  },
  "values.d.mts": {
    EmbeddedValue: ["@typeParam", "@remarks"],
    e: ["@remarks", "@example"],
  },
  "text.d.mts": {
    TextFieldOptions: ["@typeParam", "@remarks"],
    TextFieldWriter: ["@remarks"],
    createTextField: ["@typeParam", "@param", "@returns"],
  },
  "devtools/index.d.mts": {
    MountEmbeddedDevtoolsOptions: ["@remarks"],
    MountedEmbeddedDevtools: ["@remarks"],
    EmbeddedDevtoolsSource: ["@remarks"],
    EmbeddedDevtoolsSinkOptions: ["@remarks"],
    StartedEmbeddedDevtoolsSink: ["@remarks"],
    createEmbeddedDevtoolsSource: ["@param", "@returns"],
    startEmbeddedDevtoolsSink: ["@param", "@returns", "@remarks"],
    mountEmbeddedDevtools: ["@param", "@returns", "@throws"],
  },
} as const;

const ENTRYPOINT_EXPORTS = {
  "browser.d.mts": [
    "ConvexEmbeddedClient",
    "EMBEDDED_ERROR_CODES",
    "EMBEDDED_SETTLEMENT_CODES",
    "EmbeddedError",
    "isEmbeddedError",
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
    "EMBEDDED_ERROR_CODES",
    "EMBEDDED_SETTLEMENT_CODES",
    "EmbeddedError",
    "isEmbeddedError",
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
    "EMBEDDED_ERROR_CODES",
    "EMBEDDED_SETTLEMENT_CODES",
    "EmbeddedError",
    "isEmbeddedError",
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
    "EMBEDDED_ERROR_CODES",
    "EMBEDDED_SETTLEMENT_CODES",
    "EmbeddedError",
    "isEmbeddedError",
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
    "DefinedEmbedded",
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
  "text.d.mts": ["TextFieldOptions", "TextFieldWriter", "createTextField"],
  "devtools/index.d.mts": [
    "EMBEDDED_DEVTOOLS_SINK_PATH",
    "MountEmbeddedDevtoolsOptions",
    "MountedEmbeddedDevtools",
    "EmbeddedDevtoolsSource",
    "EmbeddedDevtoolsSinkOptions",
    "StartedEmbeddedDevtoolsSink",
    "createEmbeddedDevtoolsSource",
    "startEmbeddedDevtoolsSink",
    "mountEmbeddedDevtools",
  ],
  "devtools/testing.d.mts": ["subscribeToDevtoolsDiagnostics"],
  "devtools/vite.d.mts": [
    "EmbeddedDevtoolsVitePlugin",
    "EmbeddedDevtoolsVitePlugins",
    "EmbeddedDevtoolsSinkFileOptions",
    "embeddedDevtools",
  ],
  "bundler.d.mts": [
    "EmbeddedBundleInput",
    "GenerateEmbeddedResult",
    "EmbeddedModuleDiagnostic",
    "EmbeddedBundleResult",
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
    "createEmbeddedBundle",
    "generateEmbedded",
    "renderEmbeddedGenerated",
    "analyzeEmbeddedSchema",
    "EmbeddedSchemaAnalysis",
  ],
} as const;

const CLIENT_METHOD_DOCS = {
  "browser.d.mts": {
    EmbeddedClient: {
      doc: ["@typeParam", "@param", "@returns", "@throws"],
      text: ["@typeParam", "@param", "@returns", "@throws"],
      count: ["@typeParam", "@param", "@returns", "@throws"],
      set: ["@typeParam", "@param", "@returns", "@throws"],
      open: ["@typeParam", "@param", "@returns", "@throws"],
      setAuth: ["@param", "@throws"],
      clearAuth: ["@throws"],
      connectionState: [],
      subscribeToConnectionState: ["@param", "@returns"],
      subscribeToMutationSettlements: ["@param", "@returns"],
      query: ["@typeParam", "@param", "@returns", "@throws"],
      mutation: ["@typeParam", "@param", "@returns", "@throws"],
      action: ["@typeParam", "@param", "@returns", "@throws"],
      watchQuery: ["@typeParam", "@param", "@returns", "@throws"],
      close: ["@returns"],
    },
  },
  "node.d.mts": {
    EmbeddedClient: {
      doc: ["@typeParam", "@param", "@returns", "@throws"],
      text: ["@typeParam", "@param", "@returns", "@throws"],
      count: ["@typeParam", "@param", "@returns", "@throws"],
      set: ["@typeParam", "@param", "@returns", "@throws"],
      open: ["@typeParam", "@param", "@returns", "@throws"],
      query: ["@typeParam", "@param", "@returns", "@throws"],
      mutation: ["@typeParam", "@param", "@returns", "@throws"],
      action: ["@typeParam", "@param", "@returns", "@throws"],
      watchQuery: ["@typeParam", "@param", "@returns", "@throws"],
      close: ["@returns"],
    },
  },
  "bun.d.mts": {
    EmbeddedClient: {
      doc: ["@typeParam", "@param", "@returns", "@throws"],
      text: ["@typeParam", "@param", "@returns", "@throws"],
      count: ["@typeParam", "@param", "@returns", "@throws"],
      set: ["@typeParam", "@param", "@returns", "@throws"],
      open: ["@typeParam", "@param", "@returns", "@throws"],
      query: ["@typeParam", "@param", "@returns", "@throws"],
      mutation: ["@typeParam", "@param", "@returns", "@throws"],
      action: ["@typeParam", "@param", "@returns", "@throws"],
      watchQuery: ["@typeParam", "@param", "@returns", "@throws"],
      close: ["@returns"],
    },
  },
  "expo/index.d.mts": {
    EmbeddedClient: {
      doc: ["@typeParam", "@param", "@returns", "@throws"],
      text: ["@typeParam", "@param", "@returns", "@throws"],
      count: ["@typeParam", "@param", "@returns", "@throws"],
      set: ["@typeParam", "@param", "@returns", "@throws"],
      open: ["@typeParam", "@param", "@returns", "@throws"],
      query: ["@typeParam", "@param", "@returns", "@throws"],
      mutation: ["@typeParam", "@param", "@returns", "@throws"],
      action: ["@typeParam", "@param", "@returns", "@throws"],
      watchQuery: ["@typeParam", "@param", "@returns", "@throws"],
      close: ["@returns"],
    },
  },
} as const;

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

  for (const [entry, classes] of Object.entries(CLIENT_METHOD_DOCS)) {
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
        for (const [methodName, tags] of Object.entries(methods)) {
          const method = classDeclaration.members.find(
            (member) => classMemberName(member) === methodName,
          );
          expect(method, `${className}.${methodName} must remain public`).toBeDefined();
          const documentation = leadingJsdoc(declaration!.source, method!);
          expect(
            documentation,
            `${className}.${methodName} must retain emitted JSDoc`,
          ).toBeDefined();
          expect(documentation!.replace(/@\w+(?:\s|$)/g, "").trim().length).toBeGreaterThan(36);
          for (const tag of tags) expect(documentation).toContain(tag);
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
        expect(documentation!.replace(/@\w+(?:\s|$)/g, "").trim().length).toBeGreaterThan(12);
      }
    });
  }

  for (const [entry, requirements] of Object.entries(SEMANTIC_SURFACES)) {
    test(`${entry} keeps semantic JSDoc for configuration and server APIs`, () => {
      const declarations = declarationClosure(entry);
      for (const [name, tags] of Object.entries(requirements)) {
        const match = declarations
          .flatMap((source) => source.statements.map((statement) => ({ source, statement })))
          .find(({ statement }) => declarationName(statement) === name);
        expect(match, `${name} must remain in ${entry}'s declaration closure`).toBeDefined();
        const documentation = leadingJsdoc(match!.source, match!.statement);
        expect(documentation, `${name} must retain emitted JSDoc`).toBeDefined();
        expect(documentation!.replace(/@\w+(?:\s|$)/g, "").trim().length).toBeGreaterThan(48);
        for (const tag of tags) expect(documentation).toContain(tag);
      }
    });
  }
});
