declare module "virtual:convex-embedded" {
  export const modules: Record<string, () => Promise<Record<string, unknown>>>;
  /**
   * The device pack a host places to install it: the manifest's name, `root`, and each file it
   * places by name (the sections, then the manifest) with its length and the URL it is served
   * from, but ICU's section, which it places from the package. A Metro build carries `bytes`,
   * base64, in place of `url`.
   */
  export const pack: {
    root: string;
    files: Record<string, { size: number; url?: string; bytes?: string }>;
  };
  export const localModules: Record<string, () => Promise<unknown>>;
  export const embeddedManifest: import("./bundler").EmbeddedFunctionManifest;
  export const embeddedSchema: import("./bundler").EmbeddedGeneratedSchema;
}

declare module "virtual:convex-embedded/identity" {
  export const embeddedIdentity: {
    moduleGraphHash: string;
    schemaHash: string;
  };
  export const embeddedShell: string | null;
}
