import { IdbSubject } from "../idb";
import type { Subject } from "../subject";

export default function subject(storageId: string): Subject {
  return new IdbSubject(storageId);
}
