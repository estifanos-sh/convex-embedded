from collections import Counter, defaultdict
from dataclasses import dataclass
import json
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path

MICROSECONDS_PER_MS = 1000


@dataclass(frozen=True, slots=True)
class Profile:
    """Self time per function per thread, from the V8 CPU samples in one Chromium trace.

    A frame is named `function url`; WASM frames carry the module's name section when it has one.
    """

    path: str
    threads: dict[str, Counter[str]]

    @classmethod
    def open(cls, path: Path) -> Profile:
        loaded = json.loads(path.read_text())
        events = loaded["traceEvents"] if isinstance(loaded, dict) else loaded
        names = {
            (event["pid"], event["tid"]): event["args"]["name"]
            for event in events
            if event.get("ph") == "M" and event.get("name") == "thread_name"
        }
        owners = {
            event["id"]: names.get((event["pid"], event["tid"]), f"{event['pid']}:{event['tid']}")
            for event in events
            if event.get("name") == "Profile"
        }
        frames: dict[str, dict[int, str]] = defaultdict(dict)
        threads: dict[str, Counter[str]] = defaultdict(Counter)
        for event in events:
            if event.get("name") != "ProfileChunk":
                continue
            data = event["args"]["data"]
            profile = data.get("cpuProfile", {})
            known = frames[event["id"]]
            for node in profile.get("nodes", ()):
                frame = node["callFrame"]
                known[node["id"]] = (
                    f"{frame.get('functionName') or '(anonymous)'} {frame.get('url', '')}"
                )
            thread = threads[owners.get(event["id"], event["id"])]
            for sample, delta in zip(
                profile.get("samples", ()),
                data.get("timeDeltas", ()),
                strict=False,
            ):
                thread[known.get(sample, "?")] += delta
        return cls(path.name, dict(threads))

    def render(self, top: int) -> str:
        lines = [self.path]
        for thread, samples in sorted(self.threads.items(), key=lambda item: -item[1].total()):
            total = samples.total()
            idle = samples["(idle) "]
            lines.append(
                f"  {thread}: {total / MICROSECONDS_PER_MS:.1f} ms sampled, "
                f"{(total - idle) / MICROSECONDS_PER_MS:.1f} ms busy",
            )
            lines.extend(
                f"    {micros / MICROSECONDS_PER_MS:8.1f} ms  {name[:140]}"
                for name, micros in samples.most_common(top)
                if name != "(idle) "
            )
        return "\n".join(lines)
