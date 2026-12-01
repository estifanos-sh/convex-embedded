// The browser module's capabilities (`docs/engineering/size.yaml`, Split): the module paths whose
// functions `build.ts wasm` moves out of the engine into a module of their own per capability,
// loaded by the first call into it (`docs/spec/runtime/code.yaml`, Cold). It imports nothing
// outside Node.

export class Capabilities {
  /**
   * Each capability and the paths it owns, a crate or a module of one. A path owns every function
   * defined under it, never one only instantiated by it: LTO keeps one copy of a generic every
   * crate instantiates alike (a `Vec<u8>`'s iterator), named after whichever crate it kept, which
   * the engine calls as often as the capability does. The kernel's and
   * the store's per-turn and per-commit glue (`kernel::sealer`, `kernel::peers`,
   * `storage::store::held`, `storage::store::fields` and its view, the maintenance that sweeps
   * `storage::store::content`) and the plain types every table holds (`sequence::schema`, `key`,
   * `id`, `values`) are engine code, so a session that never seals, links, merges or searches
   * never reaches a module. Online sync is no capability: the
   * replication driver, the core's client and the JSON sync edge are engine code.
   */
  static readonly LIST: Readonly<Record<string, readonly (readonly string[])[]>> = {
    seal: [
      ["seal"],
      ["hpke"],
      ["aes_gcm_siv"],
      ["x25519_dalek"],
      ["chacha20poly1305"],
      ["kernel", "sealer", "keys"],
      ["kernel", "sealer", "files"],
      ["storage", "keyspace", "keyrings"],
      ["storage", "store", "views", "keyrings"],
    ],
    peers: [
      ["endpoint"],
      ["noq_proto"],
      ["rustls"],
      ["rustls_pki_types"],
      ["ring"],
      ["blake3"],
      ["webpki"],
      ["webpki_roots"],
      ["node", "web", "endpoint"],
    ],
    merge: [
      ...[
        "chunk",
        "diff",
        "dir",
        "fits",
        "flat",
        "fold",
        "leaf",
        "marks",
        "mint",
        "op",
        "shared",
        "tree",
      ].map((module) => ["sequence", module]),
      ["storage", "held"],
    ],
    search: [
      ["storage", "store", "search"],
      ["storage", "keyspace", "search"],
    ],
    temporal: [
      ["runtime", "native", "intl", "temporal"],
      ["temporal_rs"],
      ["ixdtf"],
      ["icu_calendar"],
      ["calendrical_calculations"],
      ["timezone_provider"],
    ],
    crypto: [
      ["runtime", "native", "crypto"],
      ["rsa"],
      ["p256"],
      ["p384"],
      ["p521"],
      ["ecdsa"],
      ["elliptic_curve"],
      ["pkcs8"],
      ["spki"],
      ["der"],
      ["sec1"],
      ["pbkdf2"],
      ["sha1"],
      ["crypto_bigint"],
      ["num_bigint_dig"],
      ["primeorder"],
      ["hmac"],
      ["signature"],
      ["ctr"],
    ],
    files: [
      ["storage", "store", "file"],
      ["storage", "store", "upload"],
      ["storage", "keyspace", "assets"],
      ["storage", "store", "views", "file"],
    ],
    forms: [["runtime", "native", "url"], ["url"], ["idna"], ["multer"], ["mime"], ["http"]],
  };

  /** C functions by name prefix: ring's own C and assembly. */
  private static readonly C: Readonly<Record<string, readonly string[]>> = {
    peers: ["ring_core_"],
  };

  private readonly rules: readonly (readonly [string, RegExp])[];

  constructor() {
    // A v0 symbol (`_R`) writes its defining path innermost first: the tags of the paths around
    // it (`N` and a namespace, `I` for generic arguments, `M`, `X` and `Y` for impls, with an
    // optional disambiguator), then the crate root as `C`, its disambiguator `s<base62>_` if any,
    // and each identifier below it as its length and its text.
    const crate = "C(?:s[0-9A-Za-z]*_)?";
    const path = (parts: readonly string[]): string =>
      `${crate}${parts.map((part) => `${part.length}${part}`).join("")}`;
    this.rules = Object.entries(Capabilities.LIST).map(([name, paths]) => {
      const rule = [
        `^_R(?:I|N[A-Za-z]|[MXY](?:s[0-9A-Za-z]*_)?)*(?:${paths.map(path).join("|")})`,
        ...(Capabilities.C[name] ?? []).map((prefix) => `^${prefix}`),
      ];
      return [name, new RegExp(rule.join("|"))] as const;
    });
  }

  /** The capability whose module holds the function named `name`, or `undefined` for the engine. */
  of(name: string): string | undefined {
    return this.rules.find(([, rule]) => rule.test(name))?.[0];
  }
}
