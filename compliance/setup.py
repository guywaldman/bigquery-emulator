"""Prepare pinned upstream compliance suites on demand."""

from functools import cache
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "target/compliance"
GOOGLESQL_REVISION = (ROOT / "compliance/googlesql/REVISION").read_text().strip()
CLOUD_REVISION = (ROOT / "compliance/bigquery/REVISION").read_text().strip()


def checkout(name, url, revision, sparse=()):
    TARGET.mkdir(parents=True, exist_ok=True)
    path = TARGET / name
    if not path.exists():
        with tempfile.TemporaryDirectory(dir=TARGET, prefix=f".{name}-") as tmp:
            subprocess.run(["git", "init", "-q", tmp], check=True)
            subprocess.run(["git", "-C", tmp, "remote", "add", "origin", url], check=True)
            if sparse:
                subprocess.run(["git", "-C", tmp, "sparse-checkout", "set", *sparse], check=True)
            subprocess.run(["git", "-C", tmp, "fetch", "-q", "--filter=blob:none", "--depth=1", "origin", revision], check=True)
            subprocess.run(["git", "-C", tmp, "checkout", "-q", "--detach", "FETCH_HEAD"], check=True)
            Path(tmp).rename(path)
    actual = subprocess.check_output(["git", "-C", str(path), "rev-parse", "HEAD"], text=True).strip()
    if actual != revision:
        raise RuntimeError(f"{path} is at {actual}, expected {revision}. Move it aside and retry.")
    return path


def google_sql():
    return checkout("googlesql", "https://github.com/google/googlesql.git", GOOGLESQL_REVISION)


def cloud_checkout():
    return checkout("google-cloud-python", "https://github.com/googleapis/google-cloud-python.git", CLOUD_REVISION,
                     ("packages/google-cloud-bigquery", "packages/google-cloud-bigquery-storage"))


@cache
def cloud_python():
    cloud = cloud_checkout()
    venv = TARGET / "cloud-venv"
    if not venv.exists():
        subprocess.run(["uv", "venv", "--python", ">=3.11", str(venv)], check=True)
    python = venv / "bin/python"
    subprocess.run([
        "uv", "pip", "install", "--python", str(python), "--exclude-newer", tomllib.loads((ROOT / "pyproject.toml").read_text())["tool"]["uv"]["exclude-newer"],
        "pytest", "pytest-xdist", "pytest-timeout", "psutil", "pycountry", "shapely",
        "pyarrow", "fastavro", "google-cloud-testutils", "google-cloud-storage",
        "google-cloud-datacatalog", "google-cloud-resource-manager",
        f"{cloud / 'packages/google-cloud-bigquery'}[all]",
        str(cloud / "packages/google-cloud-bigquery-storage"),
    ], cwd=ROOT, check=True)
    return python


@cache
def fetch_fixtures(storage=False):
    fixture_dir = TARGET / "fixtures"
    command = [sys.executable, str(ROOT / "compliance/bigquery/fetch_fixtures.py"), str(fixture_dir)]
    if storage:
        command.append("--storage")
    subprocess.run(command, check=True)
    if not storage:
        subprocess.run([str(cloud_python()), str(ROOT / "compliance/bigquery/fetch_ethereum.py"), str(fixture_dir)], check=True)
    return fixture_dir


def google_cloud(suite, fixtures=False):
    if suite not in ("bigquery", "storage", "reconnect"):
        raise ValueError(f"Unknown compliance suite: {suite}")
    if sys.platform != "darwin" or not shutil.which("sandbox-exec"):
        raise RuntimeError("Google Cloud compliance requires macOS sandbox-exec for loopback isolation")
    cloud = cloud_checkout()
    python = cloud_python()
    if fixtures:
        fixture_dir = fetch_fixtures(storage=suite != "bigquery")
    env = dict(os.environ, BQ_COMPLIANCE_SANDBOX="1")
    sandbox = ["sandbox-exec", "-f", str(ROOT / "compliance/bigquery/loopback.sb"), str(python)]
    if suite == "bigquery":
        subprocess.run([*sandbox, "-m", "pytest", str(ROOT / "compliance/bigquery/test_tag_services.py")], cwd=ROOT, env=env, check=True)
    command = [*sandbox, str(ROOT / "compliance/bigquery/run.py"), str(cloud), "--output", str(TARGET / suite)]
    if suite != "bigquery":
        command += ["--suite", "storage"]
    if suite == "reconnect":
        command += ["--abort-append-after", "10"]
    if fixtures:
        command += ["--fixtures", str(fixture_dir)]
    subprocess.run(command, cwd=ROOT, env=env, check=True)
