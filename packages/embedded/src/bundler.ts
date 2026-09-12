export {
  createEmbeddedBundle,
  generateEmbedded,
  renderEmbeddedGenerated,
  type AppArtifact,
  type AppArtifactModule,
  type EmbeddedBundleInput,
  type EmbeddedBundleResult,
  type EmbeddedFunctionKind,
  type EmbeddedFunctionManifest,
  type EmbeddedFunctionManifestEntry,
  type EmbeddedFunctionVisibility,
  type EmbeddedGeneratedIdentity,
  type EmbeddedGeneratedSchema,
  type EmbeddedModuleDiagnostic,
  type FunctionPlacement,
  type GenerateEmbeddedResult,
  type LocalExportDescriptor,
  type LocalSetupDescriptor,
} from "./bundler/bundle";
export { analyzeEmbeddedSchema } from "./schema/define";
export type { EmbeddedSchemaAnalysis } from "./schema/define";
