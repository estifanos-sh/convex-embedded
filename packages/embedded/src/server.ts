export { defineEmbedded, type DefineEmbeddedOptions, type DefinedEmbedded } from "./server/define";
export type { EmbeddedQueryBuilder } from "./server/query";
export {
  countField,
  docField,
  setField,
  textField,
  type CountFieldCapability,
  type DocFieldCapability,
  type SetFieldCapability,
  type TextFieldCapability,
} from "./schema/document";
