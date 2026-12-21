"""Render IFC geometry in a process with its own OCCT libraries."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path


def collect_isolated_ifc_preview(model, motion, max_preview_bytes: int) -> str | None:
    with tempfile.TemporaryDirectory(prefix="duc-ifc-preview-") as directory:
        source = Path(directory) / "model.ifc"
        destination = Path(directory) / "preview.json"
        source.write_text(model.to_string(), encoding="utf-8")
        process = subprocess.run(
            [sys.executable, "-m", "ducpy.tessellate.ifc_process", str(source), str(destination)],
            input=json.dumps({"motion": motion, "max_preview_bytes": max_preview_bytes}),
            capture_output=True,
            text=True,
        )
        if process.returncode:
            raise RuntimeError(f"IFC geometry process failed ({process.returncode}): {process.stderr.strip()}")
        return destination.read_text(encoding="utf-8") or None


if __name__ == "__main__":
    from .shims import scopture_collect_ifc_preview

    options = json.load(sys.stdin)
    preview = scopture_collect_ifc_preview(
        {"__scopture_model_motion__": options["motion"]},
        output_path=sys.argv[1], max_preview_bytes=options["max_preview_bytes"],
    )
    Path(sys.argv[2]).write_text(preview or "", encoding="utf-8")
