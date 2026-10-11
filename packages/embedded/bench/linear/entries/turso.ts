import type { Subject } from "../subject";
import { TursoSubject } from "../turso";

export default function subject(storageId: string): Subject {
  return new TursoSubject(storageId);
}
