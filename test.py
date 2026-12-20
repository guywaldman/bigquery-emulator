#!/usr/bin/env python3
"""Run the workspace, E2E, and upstream compliance suites."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
from time import perf_counter

from compliance.setup import ROOT, TARGET, google_cloud, google_sql

LOCAL = ("rust", "e2e", "cli", "terraform")
PAIR = ("rest", "adapter")
GOOGLESQL = ("googlesql-tests", "scalar", PAIR)
CLOUD = ("bigquery", "storage", "reconnect")
COMPLIANCE = (*GOOGLESQL, *CLOUD)
ALL = (*LOCAL, *COMPLIANCE)
GROUPS = {"all": ALL, "compliance": COMPLIANCE, "googlesql": GOOGLESQL}
SUITES = (*LOCAL, "googlesql-tests", "scalar", *PAIR, *CLOUD)
NO_SERVER = ("rust", "googlesql-tests")


def run_suite(name, fixtures, checkout=None):
    if name == "rust":
        subprocess.run(["cargo", "test", "--locked", "--workspace"], check=True)
    elif name == "e2e":
        subprocess.run([sys.executable, "e2e/run.py", "--skip-build"], check=True)
    elif name == "cli":
        subprocess.run([sys.executable, "e2e/cli.py"], check=True)
    elif name == "terraform":
        from e2e.run import emulator

        with emulator("local-emulator-token") as env:
            subprocess.run([sys.executable, "e2e/terraform/run.py"], env=env, check=True)
    elif name == "googlesql-tests":
        subprocess.run([
            sys.executable, "-m", "unittest", "discover",
            "-s", "compliance/googlesql", "-p", "test_*.py",
        ], check=True)
    elif name in ("scalar", "rest", "adapter"):
        checkout = checkout or google_sql()
        if name == "scalar":
            report = TARGET / "scalar.json"
            command = [
                sys.executable, "compliance/googlesql/functions.py", str(checkout),
                "--output", str(report),
            ]
        else:
            report = TARGET / name / "final-report.json"
            command = [
                sys.executable, "compliance/googlesql/files.py", str(checkout),
                "--output-dir", str(report.parent),
            ]
            if name == "adapter":
                target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
                binary = "googlesql_compliance.exe" if os.name == "nt" else "googlesql_compliance"
                command += ["--server-binary", str(target / "debug/examples" / binary)]
        subprocess.run(command, check=True)
        print(f"GoogleSQL report written to {report}", flush=True)
    else:
        google_cloud(name, fixtures=fixtures)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", nargs="?", default="all", choices=(*GROUPS, *SUITES))
    parser.add_argument("--fixtures", action="store_true", help="download public compliance fixtures")
    args = parser.parse_args()
    os.chdir(ROOT)
    suites = GROUPS.get(args.suite, (args.suite,))
    failed = []
    build_error = None
    if any(suite == PAIR or suite not in NO_SERVER for suite in suites):
        command = ["cargo", "build", "--locked"]
        if PAIR in suites or "adapter" in suites:
            command += ["--workspace", "--bin", "bigquery-emulator", "--example", "googlesql_compliance"]
        try:
            subprocess.run(command, check=True)
        except (OSError, subprocess.CalledProcessError) as error:
            build_error = error
            print(f"build failed: {error}", file=sys.stderr, flush=True)

    def run(name, checkout=None):
        print(f"\n=== {name} ===", flush=True)
        started = perf_counter()
        try:
            if build_error and name not in NO_SERVER:
                raise RuntimeError("required build failed")
            run_suite(name, args.fixtures, checkout)
            return None
        except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
            print(f"{name} failed: {error}", file=sys.stderr, flush=True)
            return name
        finally:
            print(f"{name}: {perf_counter() - started:.1f}s", flush=True)

    for suite in suites:
        if suite == PAIR:
            try:
                checkout = google_sql()
            except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
                print(f"GoogleSQL checkout failed: {error}", file=sys.stderr, flush=True)
                failed.extend(PAIR)
                continue
            with ThreadPoolExecutor(max_workers=2) as pool:
                results = list(pool.map(lambda name: run(name, checkout), PAIR))
            failed.extend(result for result in results if result)
        else:
            result = run(suite)
            if result:
                failed.append(result)
    if failed:
        print("\nFailed: " + ", ".join(failed), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
