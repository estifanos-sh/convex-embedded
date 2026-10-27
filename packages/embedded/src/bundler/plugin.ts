import path from "node:path";

import { Application, type ApplicationInput } from "./application";
import { Bundle } from "./bundle";
import type { Project } from "./project";
import { ShellWorker } from "./shell";
import {
  MODULE_ENTRY,
  SERVER_ENTRY,
  Virtual,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
  VIRTUAL_SERVER_MODULE_ID,
} from "./virtual";

/** What a host bundler hands a load hook: where to register watched files and report. */
export interface Host {
  addWatchFile?(id: string): void;
}

/** What a host bundler asks of the embedded graph; each framework adapter maps its hooks onto it. */
export interface Bundler {
  resolve(id: string, importer?: string): Promise<string | null> | string | null;
  load(id: string, host?: Host): Promise<string | null> | string | null;
}

type State =
  | { kind: "idle" }
  | { kind: "pending"; bundle: Promise<Bundle> }
  | { kind: "ready"; bundle: Bundle };

const RESOLVED_REGISTRY = `\0${VIRTUAL_MODULE_ID}`;
const RESOLVED_IDENTITY = `\0${VIRTUAL_IDENTITY_MODULE_ID}`;
const RESOLVED_SERVER = `\0${VIRTUAL_SERVER_MODULE_ID}`;
const RESOLVED_FACADE_PREFIX = `\0${Virtual.facade.prefix}`;

/**
 * The embedded graph as one bundler process sees it: opened once per configured root, served
 * through the virtual registry, identity, and facade modules, and reopened when a source
 * under a watched root changes.
 */
export class Plugin implements Bundler {
  application: Application;
  /** The project the last bundle opened, its schema evaluated as it opened. */
  project: Project | undefined;
  readonly shell = new ShellWorker();
  private state: State = { kind: "idle" };

  constructor(
    private readonly input: ApplicationInput,
    root: string,
    private readonly signingKey?: string,
  ) {
    this.application = new Application(input, root);
  }

  /** Re-roots the application when the host resolves a root other than the working directory. */
  configure(root: string): void {
    const application = new Application(this.input, root);
    if (application.root !== this.application.root) this.reset(application);
  }

  /**
   * The bundle of the current root, opened and its generated contract written once. An open that
   * an invalidation or a re-rooting overtook writes nothing and answers the newer open's bundle.
   */
  open(): Promise<Bundle> {
    if (this.state.kind === "ready") return Promise.resolve(this.state.bundle);
    if (this.state.kind === "pending") return this.state.bundle;
    const bundle: Promise<Bundle> = this.application.project().then(async (project) => {
      if (!this.opening(bundle)) return this.open();
      this.project = project;
      const opened = await Bundle.open(project);
      if (!this.opening(bundle)) return this.open();
      // The device bundle the compile builds imports the contract, which a fresh project lacks.
      await opened.generated.write();
      if (!this.opening(bundle)) return this.open();
      await opened.compile(this.signingKey);
      if (!this.opening(bundle)) return this.open();
      await opened.generated.write();
      if (!this.opening(bundle)) return this.open();
      this.state = { bundle: opened, kind: "ready" };
      return opened;
    });
    this.state = { bundle, kind: "pending" };
    return bundle;
  }

  /**
   * Forgets the open bundle when `file` is a source of it, the schema among them, or a file that
   * decides where the application is (`Application.reads`); says whether it was. The files the
   * bundle writes are none: writing them reopens nothing.
   */
  invalidate(file: string): boolean {
    const resolved = path.resolve(file);
    if (this.application.reads(resolved)) {
      this.reset(new Application(this.input, this.application.root));
      return true;
    }
    const { project } = this;
    if (project === undefined) return false;
    if (resolved === project.generatedPath || project.generates(resolved)) return false;
    const source =
      project.source(resolved) ||
      (this.state.kind === "ready" && this.state.bundle.files.has(path.normalize(file)));
    if (source) this.state = { kind: "idle" };
    return source;
  }

  resolve(id: string, importer?: string): Promise<string | null> | string | null {
    if (id === VIRTUAL_MODULE_ID) return RESOLVED_REGISTRY;
    if (id === VIRTUAL_IDENTITY_MODULE_ID) return RESOLVED_IDENTITY;
    if (id === SERVER_ENTRY || id === MODULE_ENTRY) return RESOLVED_SERVER;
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
      const base = path.normalize(
        path.isAbsolute(id) ? id : path.resolve(path.dirname(importer.replace(/\?.*$/s, "")), id),
      );
      return this.use((bundle) => {
        const file = bundle.localImports.get(base);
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
    if (id === RESOLVED_SERVER) return Virtual.server();
    if (
      id !== RESOLVED_REGISTRY &&
      id !== RESOLVED_IDENTITY &&
      !id.startsWith(RESOLVED_FACADE_PREFIX)
    ) {
      return null;
    }
    return this.use((bundle) => {
      host.addWatchFile?.(bundle.project.convexDir);
      for (const dir of bundle.project.localDirs) host.addWatchFile?.(dir);
      for (const file of bundle.files) host.addWatchFile?.(file);
      if (id === RESOLVED_REGISTRY) return bundle.virtual.registry();
      if (id === RESOLVED_IDENTITY) return bundle.virtual.identity(this.shell.url);
      const file = Virtual.facade.decode(id.slice(1));
      return file === undefined ? null : (bundle.virtual.facade(file) ?? null);
    });
  }

  private reset(application: Application): void {
    this.application = application;
    this.project = undefined;
    this.state = { kind: "idle" };
  }

  private opening(bundle: Promise<Bundle>): boolean {
    return this.state.kind === "pending" && this.state.bundle === bundle;
  }

  private use<T>(read: (bundle: Bundle) => T): T | Promise<T> {
    return this.state.kind === "ready" ? read(this.state.bundle) : this.open().then(read);
  }

  /** Vite's dev import analysis probes a directory import; a project root answers its schema. */
  private probe(id: string): string | null {
    if (this.project === undefined) return null;
    const directory = path.resolve(id);
    const { convexDir, localDirs, schemaPath } = this.project;
    return directory === convexDir || localDirs.includes(directory) ? schemaPath : null;
  }
}
