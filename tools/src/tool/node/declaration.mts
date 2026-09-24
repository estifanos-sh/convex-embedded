// Evaluates the contract declaration module (Node strips its types) and prints the value it declares.
import { pathToFileURL } from "node:url";

const { WIRE_DECLARATION, MOBILE_DECLARATION } = await import(pathToFileURL(process.argv[2]).href);
process.stdout.write(JSON.stringify({ ...WIRE_DECLARATION, mobile: MOBILE_DECLARATION }));
