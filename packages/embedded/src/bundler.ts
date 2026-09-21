export {
  Bundle,
  type AppArtifact,
  type AppArtifactModule,
  type EmbeddedFunctionKind,
  type EmbeddedFunctionManifest,
  type EmbeddedFunctionManifestEntry,
  type EmbeddedFunctionVisibility,
  type EmbeddedModuleDiagnostic,
  type LocalExportDescriptor,
  type LocalSetupDescriptor,
} from "./bundler/bundle";
export type { EmbeddedGeneratedIdentity } from "./bundler/generated";
export type { FunctionPlacement } from "./bundler/graph";
export { Project, type EmbeddedGeneratedSchema, type ProjectInput } from "./bundler/project";
export { analyzeEmbeddedSchema } from "./schema/define";
export type { EmbeddedSchemaAnalysis } from "./schema/define";
