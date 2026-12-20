import { Subtle } from "./crypto/subtle";
import type { Globals } from "./globals";
import { Uncatchable } from "./uncatchable";
import type { Keyed, Uncaught } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Keyed} */
const required = (length: number, needed: number, prefix: string): void => {
  if (length < needed) {
    throw new TypeError(
      `${prefix}: ${needed} argument${needed === 1 ? "" : "s"} required, but only ${length} present.`,
    );
  }
};

const INTEGER_ARRAYS = [
  Int8Array,
  Uint8Array,
  Uint8ClampedArray,
  Int16Array,
  Uint16Array,
  Int32Array,
  Uint32Array,
  BigInt64Array,
  BigUint64Array,
];

const METHOD = { enumerable: true, configurable: true, writable: true };

/** {@link Keyed} */
const ENTROPY = 65_536;

/** {@link Keyed} {@link Uncaught} */
export class Cryptography {
  constructor(readonly globals: Globals) {}

  install(): void {
    const natives = this.globals.engine.natives;
    const random = natives.random;
    const operations = new Subtle(natives.crypto, natives.run);
    const uncatchable = new Uncatchable(natives.run);

    class SubtleCrypto {
      constructor() {
        uncatchable.fail("Illegal constructor: SubtleCrypto");
      }

      async digest(algorithm: unknown, data: unknown): Promise<ArrayBuffer> {
        required(arguments.length, 2, "Failed to execute 'digest' on 'SubtleCrypto'");
        return operations.digest(algorithm, data);
      }

      async encrypt(algorithm: unknown, key: unknown, data: unknown): Promise<ArrayBuffer> {
        required(arguments.length, 3, "Failed to execute 'encrypt' on 'SubtleCrypto'");
        return operations.encrypt(algorithm, key, data);
      }

      async decrypt(algorithm: unknown, key: unknown, data: unknown): Promise<ArrayBuffer> {
        required(arguments.length, 3, "Failed to execute 'decrypt' on 'SubtleCrypto'");
        return operations.decrypt(algorithm, key, data);
      }

      async sign(algorithm: unknown, key: unknown, data: unknown): Promise<ArrayBuffer> {
        required(arguments.length, 3, "Failed to execute 'sign' on 'SubtleCrypto'");
        return operations.sign(algorithm, key, data);
      }

      async importKey(
        format: unknown,
        keyData: unknown,
        algorithm: unknown,
        extractable: unknown,
        keyUsages: unknown,
      ): Promise<object> {
        required(arguments.length, 5, "Failed to execute 'importKey' on 'SubtleCrypto'");
        return operations.importKey(format, keyData, algorithm, Boolean(extractable), keyUsages);
      }

      async exportKey(
        format: unknown,
        key: unknown,
      ): Promise<ArrayBuffer | Record<string, unknown>> {
        required(arguments.length, 2, "Failed to execute 'exportKey' on 'SubtleCrypto'");
        return operations.exportKey(format, key);
      }

      async deriveBits(
        algorithm: unknown,
        baseKey: unknown,
        length: unknown,
      ): Promise<ArrayBuffer> {
        required(arguments.length, 3, "Failed to execute 'deriveBits' on 'SubtleCrypto'");
        return operations.deriveBits(algorithm, baseKey, length);
      }

      async deriveKey(
        algorithm: unknown,
        baseKey: unknown,
        derivedKeyType: unknown,
        extractable: unknown,
        keyUsages: unknown,
      ): Promise<object> {
        required(arguments.length, 5, "Failed to execute 'deriveKey' on 'SubtleCrypto'");
        return operations.deriveKey(
          algorithm,
          baseKey,
          derivedKeyType,
          Boolean(extractable),
          keyUsages,
        );
      }

      async verify(
        algorithm: unknown,
        key: unknown,
        signature: unknown,
        data: unknown,
      ): Promise<boolean> {
        required(arguments.length, 4, "Failed to execute 'verify' on 'SubtleCrypto'");
        return operations.verify(algorithm, key, signature, data);
      }

      async encapsulateKey(
        encapsulationAlgorithm: unknown,
        encapsulationKey: unknown,
        sharedKeyAlgorithm: unknown,
        extractable: unknown,
        keyUsages: unknown,
      ): Promise<Record<string, object>> {
        required(arguments.length, 5, "Failed to execute 'encapsulateKey' on 'SubtleCrypto'");
        return operations.encapsulateKey(
          encapsulationAlgorithm,
          encapsulationKey,
          sharedKeyAlgorithm,
          Boolean(extractable),
          keyUsages,
        );
      }

      async encapsulateBits(
        encapsulationAlgorithm: unknown,
        encapsulationKey: unknown,
      ): Promise<Record<string, ArrayBuffer>> {
        required(arguments.length, 2, "Failed to execute 'encapsulateBits' on 'SubtleCrypto'");
        return operations.encapsulateBits(encapsulationAlgorithm, encapsulationKey);
      }

      async decapsulateKey(
        decapsulationAlgorithm: unknown,
        decapsulationKey: unknown,
        ciphertext: unknown,
        sharedKeyAlgorithm: unknown,
        extractable: unknown,
        keyUsages: unknown,
      ): Promise<object> {
        required(arguments.length, 6, "Failed to execute 'decapsulateKey' on 'SubtleCrypto'");
        return operations.decapsulateKey(
          decapsulationAlgorithm,
          decapsulationKey,
          ciphertext,
          sharedKeyAlgorithm,
          Boolean(extractable),
          keyUsages,
        );
      }

      async decapsulateBits(
        decapsulationAlgorithm: unknown,
        decapsulationKey: unknown,
        ciphertext: unknown,
      ): Promise<ArrayBuffer> {
        required(arguments.length, 3, "Failed to execute 'decapsulateBits' on 'SubtleCrypto'");
        return operations.decapsulateBits(decapsulationAlgorithm, decapsulationKey, ciphertext);
      }

      async wrapKey(): Promise<never> {
        return uncatchable.unimplemented("wrapKey", "SubtleCrypto");
      }

      async unwrapKey(): Promise<never> {
        return uncatchable.unimplemented("unwrapKey", "SubtleCrypto");
      }

      async generateKey(
        algorithm: unknown,
        extractable: unknown,
        keyUsages: unknown,
      ): Promise<object> {
        required(arguments.length, 3, "Failed to execute 'generateKey' on 'SubtleCrypto'");
        return operations.generateKey(algorithm, Boolean(extractable), keyUsages);
      }

      inspect(): string {
        return "SubtleCrypto {}";
      }
    }
    Object.defineProperties(SubtleCrypto.prototype, {
      [Symbol.toStringTag]: {
        value: "SubtleCrypto",
        enumerable: false,
        writable: false,
        configurable: true,
      },
      encrypt: METHOD,
      decrypt: METHOD,
      sign: METHOD,
      verify: METHOD,
      digest: METHOD,
      generateKey: METHOD,
      deriveKey: METHOD,
      deriveBits: METHOD,
      importKey: METHOD,
      exportKey: METHOD,
      wrapKey: METHOD,
      unwrapKey: METHOD,
      encapsulateKey: METHOD,
      encapsulateBits: METHOD,
      decapsulateKey: METHOD,
      decapsulateBits: METHOD,
    });
    const subtle: object = Object.create(SubtleCrypto.prototype);

    class QuotaExceededError extends DOMException {
      constructor(message = "") {
        super(message, "QuotaExceededError");
      }
    }

    class Crypto {
      constructor() {
        uncatchable.fail("Illegal constructor: Crypto");
      }

      getRandomValues<T extends ArrayBufferView>(typedArray: T): T {
        required(arguments.length, 1, "Failed to execute 'getRandomValues' on 'Crypto'");
        if (!INTEGER_ARRAYS.some((type) => typedArray instanceof type)) {
          throw new DOMException(
            "The provided ArrayBufferView is not an integer array type",
            "TypeMismatchError",
          );
        }
        if (typedArray.byteLength > ENTROPY) {
          throw new QuotaExceededError(
            `Byte length (${typedArray.byteLength}) exceeds the number of bytes of entropy available via this API (${ENTROPY})`,
          );
        }
        const values = new Uint8Array(random.bytes(typedArray.byteLength));
        new Uint8Array(typedArray.buffer, typedArray.byteOffset, typedArray.byteLength).set(values);
        return typedArray;
      }

      randomUUID(): string {
        return random.uuid();
      }

      get subtle(): object {
        return subtle;
      }

      inspect(): string {
        return "Crypto {}";
      }
    }
    Object.defineProperties(Crypto.prototype, {
      [Symbol.toStringTag]: {
        value: "Crypto",
        enumerable: false,
        writable: false,
        configurable: true,
      },
      subtle: { enumerable: true },
      getRandomValues: METHOD,
      randomUUID: METHOD,
    });
    const crypto: object = Object.create(Crypto.prototype);

    const global = globalThis;
    Object.defineProperty(global, "CryptoKey", {
      value: operations.keyring.type,
      writable: true,
      enumerable: true,
      configurable: true,
    });
    Object.defineProperty(global, "Crypto", {
      value: Crypto,
      enumerable: false,
      configurable: true,
    });
    Object.defineProperty(global, "QuotaExceededError", {
      value: QuotaExceededError,
      enumerable: false,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(global, "SubtleCrypto", {
      value: SubtleCrypto,
      enumerable: false,
      configurable: true,
    });
    Object.defineProperty(global, "crypto", {
      get: () => crypto,
      enumerable: true,
      configurable: true,
    });
  }
}
