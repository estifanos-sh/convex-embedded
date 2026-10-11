import { EngineSubject } from "../engine";
import type { Subject } from "../subject";

export default function subject(storageId: string): Subject {
  return new EngineSubject(storageId);
}
