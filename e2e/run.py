"""Run SDK tests against isolated, in-memory servers."""

import argparse
import os
import signal
import subprocess
import sys
import tempfile
import threading
from contextlib import contextmanager, nullcontext
from pathlib import Path

root = Path(__file__).resolve().parents[1]
os.chdir(root)
target = Path(os.environ.get("CARGO_TARGET_DIR", "target")).resolve()
binary = target / "debug" / ("bigquery-emulator.exe" if os.name == "nt" else "bigquery-emulator")


@contextmanager
def server(*, database=None, export_dir=None, token=None, storage_endpoint=None, log_level="info", log_path=None):
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.pop("STORAGE_EMULATOR_HOST", None)
    if storage_endpoint:
        env["STORAGE_EMULATOR_HOST"] = storage_endpoint
    env.pop("BQ_EMULATOR_TOKEN", None)
    if token:
        env["BQ_EMULATOR_TOKEN"] = token
    directory = tempfile.TemporaryDirectory() if export_dir is None else nullcontext(str(export_dir))
    args = [binary, "--port", "0", "--grpc-port", "0", "--log-level", log_level]
    if database is not None:
        args.extend(["--database", database])
    with (
        directory as exports,
        subprocess.Popen(
            [*args, "--export-dir", exports],
            env=env,
            stderr=subprocess.PIPE,
            text=True,
        ) as process,
    ):
        reader = None
        errors = []
        try:
            rest = process.stderr.readline().strip()
            grpc = process.stderr.readline().strip()
            if not rest.startswith("REST ") or not grpc.startswith("Storage gRPC "):
                raise RuntimeError(f"Emulator startup failed\n{rest}\n{grpc}")
            if log_path is not None:
                def drain():
                    try:
                        with Path(log_path).open("w") as log:
                            for line in process.stderr:
                                log.write(line)
                                log.flush()
                    except Exception as error:
                        errors.append(error)

                reader = threading.Thread(target=drain, daemon=True)
                reader.start()
            env.update(
                BIGQUERY_ENDPOINT=rest.removeprefix("REST "),
                BIGQUERY_STORAGE_ENDPOINT=grpc.removeprefix("Storage gRPC "),
                EXPORT_DIR=exports,
            )
            yield env, process
        finally:
            unexpected_exit = reader is not None and process.poll() is not None
            forced_stop = False
            if process.poll() is None:
                process.send_signal(signal.SIGINT if os.name == "posix" else signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                    forced_stop = True
            if reader is not None:
                reader.join(timeout=5)
                if reader.is_alive():
                    raise RuntimeError("Emulator log reader did not stop")
                if errors:
                    raise RuntimeError("Failed to capture emulator log") from errors[0]
                if forced_stop:
                    raise RuntimeError("Emulator did not stop gracefully")
                if unexpected_exit or process.returncode not in (0, -signal.SIGINT, -signal.SIGTERM):
                    raise RuntimeError(f"Emulator exited unexpectedly: {process.returncode}")


@contextmanager
def emulator(token=None):
    with server(token=token) as (env, _):
        yield env


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--terraform", action="store_true", help="also run the Google provider lifecycle")
    parser.add_argument("--heavy", action="store_true", help="run the larger stress workload")
    parser.add_argument("--skip-build", action="store_true", help="use an existing debug server binary")
    args = parser.parse_args()
    if not args.skip_build:
        subprocess.run(["cargo", "build", "--locked"], check=True)
    with emulator() as env:
        for script in ["python.py", "analytics.py", "geography.py", "jobs.py", "exports.py", "storage.py"]:
            subprocess.run([sys.executable, f"e2e/{script}"], env=env, check=True)
        subprocess.run(["go", "test", "-count=1", "./..."], cwd="e2e/go", env=env, check=True)
        subprocess.run(
            ["cargo", "run", "--locked", "--manifest-path", "e2e/rust/Cargo.toml"], env=env, check=True
        )
        stress = [sys.executable, "e2e/stress.py"]
        if args.heavy:
            stress.append("--heavy")
        subprocess.run(stress, env=env, check=True)
    subprocess.run([sys.executable, "e2e/chaos.py"], check=True)
    subprocess.run([sys.executable, "e2e/gcs.py"], check=True)
    with emulator("local-emulator-token") as env:
        subprocess.run([sys.executable, "e2e/auth.py"], env=env, check=True)
        if args.terraform:
            subprocess.run([sys.executable, "e2e/terraform/run.py"], env=env, check=True)
