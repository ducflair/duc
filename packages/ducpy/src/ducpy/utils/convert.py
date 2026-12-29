"""
Utilities for converting between Python snake_case and Rust/JSON camelCase naming,
and for flattening/nesting element structures to match the Rust serde layout.
"""

from __future__ import annotations

import re
from dataclasses import asdict, is_dataclass
from functools import lru_cache
from typing import Any, Dict, List, Optional, Union

_CAMEL_RE1 = re.compile(r"(.)([A-Z][a-z]+)")
_CAMEL_RE2 = re.compile(r"([a-z0-9])([A-Z])")


# A drawing repeats a few hundred field names millions of times. The bound covers
# custom data, whose keys are not limited to the schema.
@lru_cache(maxsize=4096)
def camel_to_snake(name: str) -> str:
    s1 = _CAMEL_RE1.sub(r"\1_\2", name)
    return _CAMEL_RE2.sub(r"\1_\2", s1).lower()


def snake_to_camel(name: str) -> str:
    parts = name.split("_")
    return parts[0] + "".join(p.title() for p in parts[1:])


# Explicit renames for snake→camel direction (Python field → Rust serde key).
# Standard snake_to_camel would produce the wrong key for these.
_SNAKE_TO_CAMEL_OVERRIDES: Dict[str, str] = {
    "duc_local_state": "localState",
    "duc_global_state": "globalState",
}

# Keys that are nested in Python dataclasses but flattened in Rust serde output.
# When serializing, these dicts are merged into the parent.
_FLATTEN_KEYS = frozenset({
    "base",
    "styles",
    "linear_base",
    "stack_element_base",
    "stack_base",
})

_IDENTITY_MAP_FIELDS = frozenset({"files", "external_files", "files_data", "revisions"})


def deep_camel_to_snake(obj: Any) -> Any:
    if isinstance(obj, dict):
        return {camel_to_snake(k): (
            {identity: deep_camel_to_snake(value) for identity, value in v.items()}
            if camel_to_snake(k) in _IDENTITY_MAP_FIELDS and isinstance(v, dict)
            else deep_camel_to_snake(v)
        ) for k, v in obj.items()}
    if isinstance(obj, list):
        return [deep_camel_to_snake(item) for item in obj]
    return obj


def deep_snake_to_camel(obj: Any) -> Any:
    if isinstance(obj, dict):
        result = {}
        for k, v in obj.items():
            ck = _SNAKE_TO_CAMEL_OVERRIDES.get(k, snake_to_camel(k))
            result[ck] = (
                {identity: deep_snake_to_camel(value) for identity, value in v.items()}
                if camel_to_snake(k) in _IDENTITY_MAP_FIELDS and isinstance(v, dict)
                else deep_snake_to_camel(v)
            )
        return result
    if isinstance(obj, list):
        return [deep_snake_to_camel(item) for item in obj]
    if is_dataclass(obj) and not isinstance(obj, type):
        return deep_snake_to_camel(asdict(obj))
    if isinstance(obj, bytes):
        return obj
    return obj


def _flatten_dict(d: dict, *, preserve_stack_base: bool = False) -> dict:
    """Recursively flatten keys that Rust serde #[serde(flatten)] would flatten.

    Stack elements keep their nested stack_base; layers, groups and regions
    flatten it. Styles are flattened in both representations.
    """
    result: dict = {}
    for k, v in d.items():
        if k in _IDENTITY_MAP_FIELDS and isinstance(v, dict):
            result[k] = {identity: _flatten_dict(value) if isinstance(value, dict) else value for identity, value in v.items()}
            continue
        if isinstance(v, dict):
            v = _flatten_dict(v, preserve_stack_base=k == "stack_element_base")
            if k in _FLATTEN_KEYS and not (k == "stack_base" and preserve_stack_base):
                result.update(v)
            else:
                result[k] = v
        else:
            result[k] = v
    return result


def to_serializable(obj: Any) -> Any:
    """Convert a value to a JSON-serializable form suitable for the Rust native module.

    Handles:
    - Dataclass instances → dict (recursively)
    - bytes → bytes (native serializer accepts PyBytes for binary fields)
    - Nested base/styles/linear_base/stack_element_base → flattened
    - snake_case keys → camelCase keys
    """
    if obj is None:
        return None
    if is_dataclass(obj) and not isinstance(obj, type):
        from ducpy.serialize import _element_to_camel, _ELEMENT_CLASS_TO_TYPE
        if type(obj).__name__ in _ELEMENT_CLASS_TO_TYPE or type(obj).__name__ == "ElementWrapper":
            return _element_to_camel(obj)
        d = {}
        for k, v in asdict(obj).items():
            d[k] = v
        d = _flatten_dict(d)
        return deep_snake_to_camel(d)
    if isinstance(obj, dict):
        return deep_snake_to_camel(_flatten_dict(obj))
    if isinstance(obj, list):
        return [to_serializable(item) for item in obj]
    if isinstance(obj, bytes):
        return obj
    return obj


def extract_embedded_code(func) -> str:
    """Extracts the body of a Python function as a clean standalone script.

    This is highly useful for defining CAD/BIM model generation code as actual,
    syntax-highlighted Python functions inside examples/tests, and then serializing
    them to DUC.

    Args:
        func: The Python function/callable to extract the body from.

    Returns:
        The body of the function as a clean, dedented string.
    """
    import inspect
    import textwrap

    if not callable(func):
        raise TypeError(f"extract_embedded_code expects a callable, got {type(func).__name__}")

    try:
        source = inspect.getsource(func)
    except OSError as exc:
        raise ValueError(
            f"Could not retrieve source code for {func.__name__ if hasattr(func, '__name__') else func}. "
            "Ensure the function is defined in a physical file rather than dynamically."
        ) from exc

    lines = source.splitlines()

    # Locate the starting 'def ' statement (skipping decorators)
    try:
        def_idx = next(i for i, line in enumerate(lines) if line.strip().startswith("def "))
    except StopIteration:
        # If no 'def ' was found (e.g. lambda), return the whole source dedented
        return textwrap.dedent(source)

    body_lines = lines[def_idx + 1:]

    # Reconstruct and dedent the body
    body_content = "\n".join(body_lines)
    return textwrap.dedent(body_content)

