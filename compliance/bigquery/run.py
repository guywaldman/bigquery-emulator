"""Run Google's pinned system tests against a loopback-only emulator on macOS."""

import argparse
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import threading

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
REVISION = "d5b2d83c7f7401c01184ee3498a842055424bc33"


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
    with module.server(log_level="info") as (env, server):

        def drain():
            with (output / "server.log").open("w") as log:
                for line in server.stderr:
                    log.write(line)
                    log.flush()

        threading.Thread(target=drain, daemon=True).start()
        env.pop("BIGQUERY_EMULATOR_HOST", None)
        env.update(PYTHONPATH=str(HERE), PROJECT_ID="local-test-project")
        if args.fixtures:
            env["BQ_FIXTURE_DIR"] = str(args.fixtures.resolve())
            subprocess.run(
                [
                    sys.executable,
                    "-c",
                    "import os; from fixtures import seed; seed(os.environ['BIGQUERY_ENDPOINT'])",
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
            "--timeout=8",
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
