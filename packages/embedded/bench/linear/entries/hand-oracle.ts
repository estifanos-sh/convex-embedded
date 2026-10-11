import { HandSubject } from "../hand";
import type { Subject } from "../subject";

export default function subject(storageId: string): Subject {
  return new HandSubject(storageId);
}
