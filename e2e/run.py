"""Run the official SDK tests against an isolated, in-memory emulator."""

import os
import subprocess
import tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
os.chdir(root)
target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
binary = target / "debug" / ("bigquery-emulator.exe" if os.name == "nt" else "bigquery-emulator")
subprocess.run(["cargo", "build", "--locked"], check=True)
env = dict(os.environ, CARGO_TARGET_DIR=str(target))
env.pop("STORAGE_EMULATOR_HOST", None)
with tempfile.TemporaryDirectory() as exports, subprocess.Popen(
    [binary, "--port", "0", "--grpc-port", "0", "--export-dir", exports],
    env=env, stderr=subprocess.PIPE, text=True,
) as server:
    try:
        rest = server.stderr.readline().strip()
        grpc = server.stderr.readline().strip()
        if not rest.startswith("REST ") or not grpc.startswith("Storage gRPC "):
            raise RuntimeError(f"Emulator startup failed\n{rest}\n{grpc}")
        env.update(
            BIGQUERY_ENDPOINT=rest.removeprefix("REST "),
            BIGQUERY_STORAGE_ENDPOINT=grpc.removeprefix("Storage gRPC "),
            EXPORT_DIR=exports,
        )
        for script in ["python.py", "exports.py"]:
            subprocess.run(["uv", "run", f"e2e/{script}"], env=env, check=True)
        subprocess.run(["go", "test", "-count=1", "./..."], cwd="e2e/go", env=env, check=True)
        subprocess.run(["cargo", "run", "--locked", "--manifest-path", "e2e/rust/Cargo.toml"], env=env, check=True)
    finally:
        server.terminate()
