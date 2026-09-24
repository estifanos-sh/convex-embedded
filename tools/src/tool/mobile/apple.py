from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class AppleSlice:
    DEVICE = "aarch64-apple-ios"

    triple: str

    @property
    def variant(self) -> str | None:
        return None if self.triple == self.DEVICE else "simulator"

    @property
    def identifier(self) -> str:
        return f"ios-arm64{'-simulator' if self.variant else ''}"
