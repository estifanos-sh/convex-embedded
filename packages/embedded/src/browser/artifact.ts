import { Opfs, type OpfsDebug } from "./opfs";
import { Artifact, type ArtifactModule } from "../storage/artifact";
import { EmbeddedError } from "../lib/error";
import { WasmAddon } from "./addon";
import { WasmInstance } from "./instance";
import { Icu } from "./icu";
import { Program } from "./program";
import { Wasi } from "./wasi";
import { Writer } from "../lib/writer";
import { reply } from "../storage/call";

/** Where the packaged artifact is served from; each omitted location is the package's own. */
export interface WasmSource {
  wasm?: URL;
  memory?: URL;
  icu?: URL;
}

export interface WasmOpenOptions {
  debug?: OpfsDebug;
  opfs?: Opfs;
  /** The artifact's module, when the worker already compiled it. */
  program?: Program;
}

const MAX_MEMORY_PAGES = Program.MAX_MEMORY_PAGES;
const STDERR_LINES = 8;

/**
 * The packaged WASM store instantiated in this worker, on its one thread, called through its own
 * exports. `stderr` is what the instance last wrote there — a Rust panic's message, when there
 * was one — so a trap can name its cause.
 */
export class WasmArtifact {
  constructor(
    readonly module: ArtifactModule,
    readonly instance: WasmInstance,
    private readonly lines: readonly string[],
  ) {}

  get stderr(): string {
    return this.lines.join("\n");
  }

  /** The URL the core's replication client dials for `deployment`, or none for one it refuses. */
  sync(deployment: string): string | undefined {
    const { instance } = this;
    const request = new Writer();
    request.str(deployment);
    const bytes = request.finish();
    return reply(
      instance.reply(instance.exports.sync_url(instance.put(bytes), bytes.length)),
      (input) => (input.bool() ? input.str() : undefined),
    );
  }

  static async open(source: WasmSource = {}, options: WasmOpenOptions = {}): Promise<WasmArtifact> {
    const { debug, opfs } = options;
    const lines: string[] = [];
    const stderr = (line: string) => {
      lines.push(line);
      if (lines.length > STDERR_LINES) lines.shift();
      console.error(line);
    };
    debug?.("worker:wasm:instantiate:start");
    const {
      module: compiled,
      metadata: { initialPages },
      icu: icuImage,
    } = await (options.program ?? Program.open(source, debug));
    // The ICU module's pages are in the memory from the start (`scripts/build.ts`, `icu`): the
    // engine's allocator grows the memory from its first allocation on, into whatever pages lie
    // past its own. ICU's data starts at the engine's last initial page, so a module that asks
    // for no page past them would be instantiated over the engine's heap.
    if (icuImage.pages <= initialPages) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `the browser ICU module asks for ${icuImage.pages} pages, none past the engine's ${initialPages}`,
      );
    }
    const initial = Math.min(icuImage.pages, MAX_MEMORY_PAGES);
    debug?.("worker:wasm:memory", {
      initial,
      maximum: MAX_MEMORY_PAGES,
    });
    const memory = linearMemory(initial);
    const wasi = new Wasi(memory, (_fd, line) => stderr(line));
    const icu = new Icu(icuImage.module, memory, wasi);
    const raw = await WebAssembly.instantiate(compiled, {
      env: {
        ...(opfs ? opfs.imports(memory) : Opfs.stub()),
        memory,
      },
      icu: icu.imports(compiled),
      wasi_snapshot_preview1: wasi.imports(),
    });
    icu.attach(raw.exports);
    const initialize = raw.exports._initialize;
    if (typeof initialize === "function") Reflect.apply(initialize, undefined, []);
    const loaded = WasmInstance.decode(raw, memory, () => lines.join("\n"));
    debug?.("worker:wasm:instantiate:done");
    const module = Artifact.decode(
      {
        bindingContractId: () => loaded.text(loaded.exports.binding_contract_id()),
        contractId: () => loaded.text(loaded.exports.contract_id()),
        Store: {
          open: (
            name: string,
            entropy: Uint8Array,
            monoMs: number,
            wallMs: number,
            selectorKey?: string,
            defaultIdentityKey?: string,
          ) =>
            WasmAddon.open(loaded, name, entropy, monoMs, wallMs, selectorKey, defaultIdentityKey),
        },
      },
      "browser WASM artifact",
    ).module;
    return new WasmArtifact(module, loaded, lines);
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
