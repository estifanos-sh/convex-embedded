// The one Bun API this package calls by name, `Bun.build` in `build.ts`, typed by what it passes
// and reads: bun-types declares `*.yaml` modules, which shadow the spec mapper's types repo-wide.
declare const Bun: {
  build(config: {
    entrypoints: string[];
    target: "bun";
    plugins: unknown[];
    external: string[];
    outdir?: string;
    compile?: { outfile: string };
  }): Promise<{ success: boolean; logs: unknown[] }>;
};
