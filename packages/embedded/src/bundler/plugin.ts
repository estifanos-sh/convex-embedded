import path from "node:path";

import { analyzeEmbeddedSchema, type ConvexEmbeddedSchema } from "../schema/define";
import { Bundle } from "./bundle";
import { Project, type ProjectInput } from "./project";
import { Virtual, VIRTUAL_IDENTITY_MODULE_ID, VIRTUAL_MODULE_ID } from "./virtual";

/** What a host bundler hands a load hook: where to register watched files and report. */
export interface Host {
  addWatchFile?(id: string): void;
  warn?(message: string): void;
}

/** What a host bundler asks of the embedded graph; each framework adapter maps its hooks onto it. */
export interface Bundler {
  resolve(id: string, importer?: string): Promise<string | null> | string | null;
  load(id: string, host?: Host): Promise<string | null> | string | null;
}

/** Where the application's sources live, as a bundler configuration names them. */
export type Layout = Omit<ProjectInput, "analysis" | "root">;

type State =
  | { kind: "idle" }
  | { kind: "pending"; bundle: Promise<Bundle> }
  | { kind: "ready"; bundle: Bundle; reported: boolean };

const RESOLVED_REGISTRY = `\0${VIRTUAL_MODULE_ID}`;
const RESOLVED_IDENTITY = `\0${VIRTUAL_IDENTITY_MODULE_ID}`;
const RESOLVED_FACADE_PREFIX = `\0${Virtual.facade.prefix}`;

/**
 * The embedded graph as one bundler process sees it: opened once per configured root, served
 * through the virtual registry, identity, and facade modules, and reopened when a source
 * under a watched root changes.
 */
export class Plugin implements Bundler {
  project: Project;
  private state: State = { kind: "idle" };

  constructor(
    schema: ConvexEmbeddedSchema,
    private readonly layout: Layout,
  ) {
    this.project = new Project({ ...layout, analysis: analyzeEmbeddedSchema(schema) });
  }

  /** Re-roots the project when the host resolves a root other than the working directory. */
  configure(root: string): void {
    if (this.project.root === path.resolve(root)) return;
    this.project = new Project({ ...this.layout, analysis: this.project.analysis, root });
    this.state = { kind: "idle" };
  }

  /** The bundle of the current root, opened and its generated contract written once. */
  open(): Promise<Bundle> {
    if (this.state.kind === "ready") return Promise.resolve(this.state.bundle);
    if (this.state.kind === "pending") return this.state.bundle;
    const bundle = Bundle.open(this.project).then(async (opened) => {
      await opened.generated.write();
      this.state = { bundle: opened, kind: "ready", reported: false };
      return opened;
    });
    this.state = { bundle, kind: "pending" };
    return bundle;
  }

  /** Forgets the open bundle when `file` is a source of it; says whether it was. */
  invalidate(file: string): boolean {
    const source =
      this.project.source(file) ||
      (this.state.kind === "ready" && this.state.bundle.files.has(path.normalize(file)));
    if (source) this.state = { kind: "idle" };
    return source;
  }

  resolve(id: string, importer?: string): Promise<string | null> | string | null {
    if (id === VIRTUAL_MODULE_ID) return RESOLVED_REGISTRY;
    if (id === VIRTUAL_IDENTITY_MODULE_ID) return RESOLVED_IDENTITY;
    const source = Virtual.source.decode(id);
    if (source !== undefined)
      return this.use((bundle) => (bundle.files.has(source) ? source : null));
    if (id.startsWith(Virtual.facade.prefix)) {
      const file = Virtual.facade.decode(id);
      if (file === undefined) return null;
      return this.use((bundle) => (bundle.local(file) === undefined ? null : `\0${id}`));
    }
    if (
      importer !== undefined &&
      !importer.startsWith("\0") &&
      (id.startsWith(".") || path.isAbsolute(id))
    ) {
      return this.use((bundle) => {
        const file = localImport(id, importer, bundle);
        return file === undefined ? null : `\0${Virtual.facade.encode(file)}`;
      });
    }
    if (importer?.startsWith(RESOLVED_FACADE_PREFIX)) {
      const file = Virtual.facade.decode(importer.slice(1));
      if (file === undefined) return null;
      return this.use((bundle) => (bundle.local(file) === undefined ? null : this.probe(id)));
    }
    if (importer !== RESOLVED_REGISTRY && importer !== RESOLVED_IDENTITY) return null;
    return this.probe(id);
  }

  load(id: string, host: Host = {}): Promise<string | null> | string | null {
    if (
      id !== RESOLVED_REGISTRY &&
      id !== RESOLVED_IDENTITY &&
      !id.startsWith(RESOLVED_FACADE_PREFIX)
    ) {
      return null;
    }
    return this.use((bundle) => {
      host.addWatchFile?.(this.project.convexDir);
      for (const dir of this.project.localDirs) host.addWatchFile?.(dir);
      for (const file of bundle.files) host.addWatchFile?.(file);
      if (id === RESOLVED_REGISTRY) {
        if (this.state.kind === "ready" && !this.state.reported) {
          this.state.reported = true;
          for (const message of bundle.warnings()) {
            if (host.warn === undefined) console.warn(message);
            else host.warn(message);
          }
        }
        return bundle.virtual.registry();
      }
      if (id === RESOLVED_IDENTITY) return bundle.virtual.identity();
      const file = Virtual.facade.decode(id.slice(1));
      return file === undefined ? null : (bundle.virtual.facade(file) ?? null);
    });
  }

  private use<T>(read: (bundle: Bundle) => T): T | Promise<T> {
    return this.state.kind === "ready" ? read(this.state.bundle) : this.open().then(read);
  }

  /** Vite's dev import analysis probes a directory import; a project root answers its schema. */
  private probe(id: string): string | null {
    const directory = path.resolve(id);
    const { convexDir, localDirs, schemaPath } = this.project;
    return directory === convexDir || localDirs.includes(directory) ? schemaPath : null;
  }
}

/** The device-only module a relative or absolute import from an application file names. */
function localImport(id: string, importer: string, bundle: Bundle): string | undefined {
  const base = path.normalize(
    path.isAbsolute(id) ? id : path.resolve(path.dirname(importer.replace(/\?.*$/s, "")), id),
  );
  for (const { file } of Object.values(bundle.localModules)) {
    if (file === base) return file;
    const extension = path.extname(file);
    if (extension !== "" && file.slice(0, -extension.length) === base) return file;
    if (path.dirname(file) === base && path.basename(file, extension) === "index") return file;
  }
  return undefined;
}
