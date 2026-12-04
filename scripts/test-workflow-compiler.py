#!/usr/bin/env python3
"""Build the isolated compiler and verify its protocol against the Rust fixture.

Requires Linux, rootless Docker with BuildKit, and the architecture's locked
Python base (about 45 MB on amd64 if uncached). A warm run takes seconds.
This crosses the image entrypoint, UID, stdin/stdout, and Python AST boundary
that the Rust consumer's graph tests cannot exercise.
"""

import json
import pathlib
import platform
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/executable-workflow"


def verify():
    options = subprocess.check_output(
        ["docker", "info", "--format", "{{json .SecurityOptions}}"], text=True
    )
    if "name=rootless" not in json.loads(options):
        raise RuntimeError("the compiler test requires rootless Docker")
    arch = {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()]
    profiles = json.loads((ROOT / "containers/images.lock.json").read_bytes())["profiles"]
    base = next(entry["reference"] for entry in profiles["python"]
                if entry["platform"] == f"linux/{arch}")
    with tempfile.TemporaryDirectory() as temp:
        iid = pathlib.Path(temp) / "image"
        subprocess.run(["docker", "build", "--network=none", "--iidfile", str(iid),
                        "--build-arg", f"BASE_IMAGE={base}",
                        str(ROOT / "containers/workflow-compiler")], check=True, timeout=180)
        image = iid.read_text().strip()
    command = ["docker", "run", "--rm", "-i", "--pull=never", "--read-only",
               "--network=none", "--cap-drop=ALL", "--security-opt=no-new-privileges",
               "--pids-limit=16", "--memory=64m", "--cpus=0.5", "--user=10001:10001",
               image, "planning.py"]
    source = (FIXTURE / "planning.py").read_bytes()
    expected = json.loads((FIXTURE / "compiled.json").read_bytes())
    first = subprocess.check_output(command, input=source, timeout=15)
    second = subprocess.check_output(command, input=source, timeout=15)
    if first != second or json.loads(first) != expected:
        raise RuntimeError("compiler output differs from repeat run or Rust fixture")
    for statement in (b"import os", b"w.unknown()", b"while True: pass"):
        bad = source.replace(b"workflow = w.build()", statement + b"\nworkflow = w.build()")
        result = subprocess.run(command, input=bad, capture_output=True, timeout=15)
        if (result.returncode != 1 or result.stdout or
                json.loads(result.stderr)["stage"] != "source_validation"):
            raise RuntimeError("expected structured rejection with no graph")
    print("Compiler fixture, byte-for-byte determinism and three source rejections passed.")


if __name__ == "__main__":
    verify()
