"""Measure workspace Rust source lines across tests and client E2E."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

os.chdir(Path(__file__).resolve().parents[1])
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument(
    "--system-duckdb", action="store_true", help="link an installed DuckDB instead of building it"
)
args = parser.parse_args()
target = Path("target/cov").resolve()
target.mkdir(parents=True, exist_ok=True)
host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
tools = (
    Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    / "lib/rustlib"
    / host
    / "bin"
)
features = []
if args.system_duckdb:
    features = ["--no-default-features", "--features", "rest,grpc,storage-compression,csv,json,avro,parquet,gzip,gcs,geo"]

objects = []
with tempfile.TemporaryDirectory(dir=target) as profiles:
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), LLVM_PROFILE_FILE=f"{profiles}/%p-%m.profraw")
    for command in (["test", "--workspace"], ["build"]):
        with tempfile.TemporaryFile(mode="w+") as log:
            result = subprocess.run(
                ["cargo", *command, "--locked", "--message-format=json-render-diagnostics", *features],
                env=dict(env, RUSTFLAGS="-C instrument-coverage"),
                stdout=log,
                check=False,
            )
            log.seek(0)
            for line in log:
                if not line.startswith('{"reason"'):
                    print(line, end="")
                    continue
                artifact = json.loads(line)
                if artifact.get("executable") and (artifact["profile"]["test"] or command == ["build"]):
                    objects.extend(["-object", artifact["executable"]])
            result.check_returncode()
    subprocess.run([sys.executable, "e2e/run.py", "--skip-build", "--terraform"], env=env, check=True)
    profile = target / "merged.profdata"
    subprocess.run([tools / "llvm-profdata", "merge", "-sparse", profiles, "-o", profile], check=True)

sources = [*Path("src").rglob("*.rs"), *Path("crates").glob("*/src/**/*.rs")]
report = [
    tools / "llvm-cov",
    "export",
    "-format=lcov",
    "-skip-functions",
    f"-instr-profile={profile}",
    *objects,
    "-sources",
    *sources,
]
with (target / "lcov.info").open("w") as file:
    subprocess.run(report, stdout=file, check=True)
lines = (target / "lcov.info").read_text().splitlines()
found = sum(int(line[3:]) for line in lines if line.startswith("LF:"))
hit = sum(int(line[3:]) for line in lines if line.startswith("LH:"))
print(f"Rust line coverage {hit}/{found} ({hit / found:.2%}), details in target/cov/lcov.info")
if hit * 100 < found * 90:
    sys.exit("Coverage below 90%")
