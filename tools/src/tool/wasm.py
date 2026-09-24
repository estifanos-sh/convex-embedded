from typing import ClassVar

from tool.core.error import InvalidError, MissingError


class Wasm:
    """A reader over a WASM module's bytes, for the memory its import section declares."""

    # The magic number and version precede the first section.
    HEADER: ClassVar[int] = 8
    IMPORT_SECTION: ClassVar[int] = 2
    FUNCTION, TABLE, MEMORY, GLOBAL = 0, 1, 2, 3
    # A u32 LEB128 spans at most five bytes, whose last shift is 28.
    MAX_SHIFT: ClassVar[int] = 28
    CONTINUATION: ClassVar[int] = 0x80
    PAYLOAD: ClassVar[int] = 0x7F
    HAS_MAXIMUM: ClassVar[int] = 1

    def __init__(self, data: bytes) -> None:
        self.data = data
        self.offset = self.HEADER

    def byte(self) -> int:
        value = self.data[self.offset]
        self.offset += 1
        return value

    def unsigned(self) -> int:
        value = shift = 0
        while True:
            if self.offset >= len(self.data) or shift > self.MAX_SHIFT:
                raise InvalidError(
                    what="a WASM unsigned LEB",
                    expected="at most 5 bytes inside the module",
                )
            byte = self.byte()
            value |= (byte & self.PAYLOAD) << shift
            if byte & self.CONTINUATION == 0:
                return value
            shift += 7

    def name(self) -> None:
        length = self.unsigned()
        self.offset += length

    def limits(self) -> int:
        """Read a limits pair and return its minimum."""
        flags = self.unsigned()
        minimum = self.unsigned()
        if flags & self.HAS_MAXIMUM:
            self.unsigned()
        return minimum

    def memory(self) -> int:
        """Return the minimum page count of the memory the module imports."""
        while self.offset < len(self.data):
            section = self.byte()
            end = self.unsigned() + self.offset
            if section == self.IMPORT_SECTION:
                return self.imported()
            self.offset = end
        raise MissingError(what="a memory import in the WASM artifact")

    def imported(self) -> int:
        for _ in range(self.unsigned()):
            self.name()
            self.name()
            match self.byte():
                case self.FUNCTION:
                    self.unsigned()
                case self.TABLE:
                    self.offset += 1
                    self.limits()
                case self.MEMORY:
                    return self.limits()
                case self.GLOBAL:
                    self.offset += 2
                case _:
                    raise InvalidError(
                        what="a WASM import kind",
                        expected="function, table, memory or global",
                    )
        raise MissingError(what="a memory import in the WASM artifact")
