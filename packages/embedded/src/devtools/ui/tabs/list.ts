import { ActivityTab } from "./activity";
import { MergeTab } from "./merge";
import { DataTab } from "./data";
import { FunctionsTab } from "./functions";
import { ReplicationTab } from "./replication";
import { SchedulerTab } from "./scheduler";
import { StorageTab } from "./storage";
import type { DevtoolsTab } from "../tab";

export const tabs: DevtoolsTab[] = [
  { id: "activity", label: "Activity", component: ActivityTab },
  { id: "data", label: "Data", component: DataTab },
  { id: "replication", label: "Replication", component: ReplicationTab },
  { id: "merge", label: "merge", component: MergeTab },
  { id: "storage", label: "Storage", component: StorageTab },
  { id: "scheduler", label: "Scheduler", component: SchedulerTab },
  { id: "functions", label: "Functions", component: FunctionsTab },
];
