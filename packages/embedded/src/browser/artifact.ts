import { Opfs, type OpfsDebug } from "./opfs";
import { Artifact } from "../storage/artifact";
import { EmbeddedError } from "../lib/error";
import { WasmAddon } from "./addon";
import { Endpoints } from "./endpoints";
import { WasmInstance } from "./instance";
import { Cold } from "./cold";
import { Icu } from "./icu";
import { Program } from "./program";
import { Wasi } from "./wasi";
import { Writer } from "../lib/writer";
import { reply } from "../storage/call";
import type { NativeArtifactStore } from "../storage/native";
import type { NativeEndpoints } from "../storage/peer";
import type { Dialed } from "../storage/artifact";
import type { Instantiated } from "../../../../docs/spec/runtime/browser.yaml";
import type { Early } from "../../../../docs/spec/sync/driver.yaml";
import type { Linked } from "../../../../docs/spec/runtime/port.yaml";

/** {@link Instantiated} {@link Linked} */
export interface WasmModule {
  readonly Store: NativeArtifactStore;
  readonly Endpoint: NativeEndpoints;
}

export interface WasmOpenOptions {
  debug?: OpfsDebug;
  opfs: Opfs;
  program: Program;
}

const MAX_MEMORY_PAGES = Program.MAX_MEMORY_PAGES;
const STDERR_LINES = 8;

/** {@link Instantiated} */
export class WasmArtifact {
  constructor(
    readonly module: WasmModule,
    readonly instance: WasmInstance,
    private readonly dialed: (deployment: string, header?: string) => readonly string[] | null,
  ) {}

  /** {@link Early} */
  dial(deployment: string, header?: string): Dialed | undefined {
    const [url, named] = this.dialed(deployment, header) ?? [];
    return url === undefined || named === undefined ? undefined : { url, header: named };
  }

  static async open(options: WasmOpenOptions): Promise<WasmArtifact> {
    const { debug, opfs } = options;
    const lines: string[] = [];
    const stderr = (line: string) => {
      lines.push(line);
      if (lines.length > STDERR_LINES) lines.shift();
      console.error(line);
    };
    debug?.("worker:wasm:instantiate:start");
    const { program } = options;
    const {
      module: compiled,
      pages: initialPages,
      icu: { pages: icuPages },
    } = program;
    // docs/spec/runtime/browser.yaml, Paged
    if (icuPages <= initialPages) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `the browser ICU module asks for ${icuPages} pages, none past the engine's ${initialPages}`,
      );
    }
    const initial = Math.min(icuPages, MAX_MEMORY_PAGES);
    debug?.("worker:wasm:memory", {
      initial,
      maximum: MAX_MEMORY_PAGES,
    });
    const memory = linearMemory(initial);
    const wasi = new Wasi(memory, (_fd, line) => stderr(line));
    const icu = new Icu(program, opfs, memory, wasi);
    const cold = new Cold(program, opfs);
    const raw = await WebAssembly.instantiate(compiled, {
      env: {
        ...opfs.imports(memory),
        memory,
      },
      icu: icu.imports(compiled),
      wasi_snapshot_preview1: wasi.imports(),
    });
    icu.attach(raw.exports);
    cold.attach(raw.exports);
    const initialize = raw.exports._initialize;
    if (typeof initialize === "function") Reflect.apply(initialize, undefined, []);
    const loaded = WasmInstance.decode(raw, memory, () => lines.join("\n"));
    debug?.("worker:wasm:instantiate:done");
    const dial = (deployment: string, header?: string) => {
      const request = new Writer();
      request.str(deployment);
      request.bool(header !== undefined);
      if (header !== undefined) request.str(header);
      const bytes = request.finish();
      return reply(loaded.reply(loaded.exports.dial(loaded.put(bytes), bytes.length)), (input) =>
        input.bool() ? [input.str(), input.str()] : null,
      );
    };
    const module: WasmModule & Record<string, unknown> = {
      bindingContractId: () => loaded.text(loaded.exports.binding_contract_id()),
      contractId: () => loaded.text(loaded.exports.contract_id()),
      dial,
      Endpoint: new Endpoints(),
      Store: {
        open: (
          name: string,
          entropy: Uint8Array,
          key: Uint8Array,
          monoMs: number,
          wallMs: number,
          selectorKey?: string,
          defaultIdentityKey?: string,
        ) =>
          WasmAddon.open(
            loaded,
            name,
            entropy,
            key,
            monoMs,
            wallMs,
            selectorKey,
            defaultIdentityKey,
          ),
        delete: (path: string) => {
          const request = new Writer();
          request.str(path);
          const bytes = request.finish();
          reply(
            loaded.reply(loaded.exports.store_delete(loaded.put(bytes), bytes.length)),
            () => undefined,
          );
        },
      },
    };
    Artifact.contracted(module, "browser WASM artifact");
    return new WasmArtifact(module, loaded, dial);
  }
}

function linearMemory(initial: number): WebAssembly.Memory {
  try {
    return new WebAssembly.Memory({ initial, maximum: MAX_MEMORY_PAGES });
  } catch (error) {
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "Insufficient memory to start the embedded store on this device. Close other tabs or apps and reload.",
      { cause: error },
    );
  }
}
