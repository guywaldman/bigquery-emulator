"""Run Google's pinned system tests against a loopback-only emulator on macOS."""

import argparse
from contextlib import ExitStack, contextmanager
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import buckets

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
REVISION = (HERE / "REVISION").read_text().strip()


@contextmanager
def tag_services_process():
    process = subprocess.Popen(
        [sys.executable, str(HERE / "tag_services.py")],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
    )
    try:
        address = process.stdout.readline().strip()
        if not address:
            raise RuntimeError("Tag services failed to start")
        yield address
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


@contextmanager
def fault_proxy_process(endpoint, abort_after):
    process = subprocess.Popen(
        [sys.executable, str(HERE / "fault_proxy.py"), endpoint, str(abort_after)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        address = process.stdout.readline().strip()
        if not address:
            raise RuntimeError("Fault proxy failed to start")
        yield address
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "checkout",
        type=Path,
        help="google-cloud-python checkout at the pinned revision",
    )
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument(
        "--workers",
        help="pytest-xdist worker count (default: 4 for BigQuery, 0 for Storage)",
    )
    parser.add_argument(
        "--fixtures", type=Path, help="directory containing the public fixture data"
    )
    parser.add_argument("--suite", choices=("bigquery", "storage"), default="bigquery")
    parser.add_argument(
        "--abort-append-after",
        type=int,
        help="inject a reconnect fault after N successful append requests per stream",
    )
    args = parser.parse_args()
    if sys.platform != "darwin" or os.environ.get("BQ_COMPLIANCE_SANDBOX") != "1":
        raise SystemExit("Run through sandbox-exec as documented in README.md")
    checkout = args.checkout.resolve()
    revision = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=checkout, text=True
    ).strip()
    if revision != REVISION:
        raise SystemExit(f"Expected {REVISION}, got {revision}")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    os.environ.pop("GOOGLE_APPLICATION_CREDENTIALS", None)
    os.environ.pop("CLOUDSDK_AUTH_ACCESS_TOKEN", None)
    os.environ.update(
        HOME=str(output),
        GOOGLE_CLOUD_PROJECT="local-test-project",
        GCLOUD_PROJECT="local-test-project",
        NO_PROXY="*",
    )
    spec = importlib.util.spec_from_file_location("e2e_run", ROOT / "e2e" / "run.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    with ExitStack() as stack:
        objects = stack.enter_context(tempfile.TemporaryDirectory())
        bucket_endpoint = stack.enter_context(buckets.serve(objects))
        env, server = stack.enter_context(
            module.server(export_dir=objects, log_level="info", log_path=output / "server.log")
        )
        env["STORAGE_EMULATOR_HOST"] = bucket_endpoint
        env["BQ_TAG_SERVICES_ENDPOINT"] = stack.enter_context(tag_services_process())
        if args.abort_append_after is not None:
            env["BIGQUERY_STORAGE_WRITE_ENDPOINT"] = stack.enter_context(
                fault_proxy_process(
                    env["BIGQUERY_STORAGE_ENDPOINT"], args.abort_append_after
                )
            )

        env.pop("BIGQUERY_EMULATOR_HOST", None)
        env.update(PYTHONPATH=str(HERE), PROJECT_ID="local-test-project")
        if args.fixtures:
            env["BQ_FIXTURE_DIR"] = str(args.fixtures.resolve())
            public_objects = args.fixtures / "cloud-samples-data"
            if public_objects.is_dir():
                shutil.copytree(
                    public_objects, Path(env["EXPORT_DIR"]) / "cloud-samples-data"
                )
            subprocess.run(
                [
                    sys.executable,
                    "-c",
                    f"import os; from fixtures import seed; seed(os.environ['BIGQUERY_ENDPOINT'], storage={args.suite == 'storage'})",
                ],
                env=env,
                check=True,
            )
        workers = args.workers or ("0" if args.suite == "storage" else "4")
        command = [
            sys.executable,
            "-m",
            "pytest",
            "tests/system",
            "-ra",
            "-n",
            workers,
            # Sequential SDK futures use randomized polling sleeps during reconnect.
            "--timeout=30"
            if args.suite == "storage" and args.abort_append_after is not None
            else "--timeout=8",
            "--timeout-method=signal",
            f"--junitxml={output / 'results.xml'}",
        ]
        with (output / "pytest.log").open("w") as log:
            package = (
                "google-cloud-bigquery-storage"
                if args.suite == "storage"
                else "google-cloud-bigquery"
            )
            result = subprocess.run(
                command,
                cwd=checkout / "packages" / package,
                env=env,
                stdout=log,
                stderr=subprocess.STDOUT,
            ).returncode
        subprocess.run(
            [sys.executable, str(HERE / "count.py"), str(output / "results.xml")],
            check=False,
        )
        return result


if __name__ == "__main__":
    sys.exit(main())
