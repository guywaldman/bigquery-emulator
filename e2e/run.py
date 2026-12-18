"""Run SDK tests against isolated, in-memory servers."""

import argparse
import os
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path

root = Path(__file__).resolve().parents[1]
os.chdir(root)
target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
binary = target / "debug" / ("bigquery-emulator.exe" if os.name == "nt" else "bigquery-emulator")


@contextmanager
def emulator(token=None):
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.pop("STORAGE_EMULATOR_HOST", None)
    env.pop("BQ_EMULATOR_TOKEN", None)
    if token:
        env["BQ_EMULATOR_TOKEN"] = token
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
            yield env
        finally:
            server.terminate()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--terraform", action="store_true", help="also run the Google provider lifecycle")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked"], check=True)
    with emulator() as env:
        for script in ["python.py", "analytics.py", "geography.py", "jobs.py", "exports.py", "storage.py"]:
            subprocess.run(["uv", "run", f"e2e/{script}"], env=env, check=True)
        subprocess.run(["go", "test", "-count=1", "./..."], cwd="e2e/go", env=env, check=True)
        subprocess.run(["cargo", "run", "--locked", "--manifest-path", "e2e/rust/Cargo.toml"], env=env, check=True)
    with emulator("local-emulator-token") as env:
        subprocess.run(["uv", "run", "e2e/auth.py"], env=env, check=True)
        if args.terraform:
            subprocess.run([sys.executable, "e2e/terraform/run.py"], env=env, check=True)
