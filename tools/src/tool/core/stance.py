from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Stance:
    """Where a workspace last stood: the operation its working copy was last checked out at.

    jj keeps it in `.jj/working_copy/checkout`, a protobuf message whose field 2 is the operation
    id (64 bytes) and whose field 3 is the workspace's name.
    """

    operation: str
    workspace: str

    OPERATION_FIELD = 0x12
    WORKSPACE_FIELD = 0x1A
    OPERATION_BYTES = 64

    @classmethod
    def decode(cls, record: bytes) -> Stance | None:
        """Return the stance `record` names, or `None` when it is not a checkout record."""
        fields: dict[int, bytes] = {}
        at = 0
        while at + 2 <= len(record):
            tag, length = record[at], record[at + 1]
            at += 2
            if at + length > len(record):
                return None
            fields[tag] = record[at : at + length]
            at += length
        operation = fields.get(cls.OPERATION_FIELD)
        workspace = fields.get(cls.WORKSPACE_FIELD)
        if operation is None or len(operation) != cls.OPERATION_BYTES or workspace is None:
            return None
        return cls(operation.hex(), workspace.decode())
