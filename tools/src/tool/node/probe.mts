// Checked in a child: Windows keeps a loaded addon locked for the life of the process.
import { createRequire } from "node:module";

const [addon, binding, wire, destination] = process.argv.slice(2);
const native: { bindingContractId?: () => string; contractId?: () => string } = createRequire(
  import.meta.url,
)(addon);
if (native.bindingContractId?.() !== binding) {
  throw new Error(`Native artifact binding contract mismatch after copy: ${destination}`);
}
if (native.contractId?.() !== wire) {
  throw new Error(`Native artifact wire contract mismatch after copy: ${destination}`);
}
