import json
import re


class Canonical:
    """The canonical JSON text a contract identity digests, and the order of surface items."""

    DIGEST = re.compile(r"sha256:[0-9a-f]{64}")

    @staticmethod
    def text(value: object) -> str:
        return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)

    @classmethod
    def mask(cls, text: str) -> str:
        """Mask every identity in `text`, so nothing is derived from itself."""
        return cls.DIGEST.sub("sha256:*", text)

    @classmethod
    def order(cls, value: object) -> str:
        """Return the sort key of a surface item: its canonical text with identities masked.

        The order cannot depend on the identities it is derived into.
        """
        return cls.mask(cls.text(value))
