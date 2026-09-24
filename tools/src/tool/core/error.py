class ToolError(Exception):
    """A step that cannot continue; the CLI prints it and exits non-zero."""
