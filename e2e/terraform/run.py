"""Exercise the Google provider against a running local emulator."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.error
import urllib.parse
import urllib.request
import uuid

source = Path(__file__).resolve().parent
endpoint = os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050").rstrip("/")
parsed = urllib.parse.urlsplit(endpoint)
if parsed.scheme != "http" or parsed.hostname not in {"127.0.0.1", "localhost", "::1"}:
    raise ValueError("BIGQUERY_ENDPOINT must be a local HTTP endpoint")
suffix = uuid.uuid4().hex
base = f"{endpoint}/bigquery/v2/projects/e2e"
dataset = f"terraform_{suffix}"


def api(method, path, body=None):
    request = urllib.request.Request(
        base + path,
        data=None if body is None else json.dumps(body).encode(),
        headers={"Content-Type": "application/json", "Authorization": "Bearer local-emulator-token"},
        method=method,
    )
    with urllib.request.urlopen(request, timeout=15) as response:
        return json.load(response)


def check_view(expected):
    response = api("POST", "/queries", {"query": f"SELECT id FROM `e2e.{dataset}.item_view` ORDER BY id"})
    assert [int(row["f"][0]["v"]) for row in response["rows"]] == expected


with tempfile.TemporaryDirectory(prefix="bq-terraform-") as directory:
    work = Path(directory)
    shutil.copy(source / "main.tf", work)
    shutil.copy(source / ".terraform.lock.hcl", work)
    common = [f"-var=endpoint={endpoint}/bigquery/v2/", f"-var=suffix={suffix}"]

    def terraform(command, description, *flags):
        subprocess.run(
            ["terraform", f"-chdir={work}", command, "-input=false", "-no-color", *flags,
             *common, f"-var=description={description}"], check=True,
        )

    subprocess.run(["terraform", f"-chdir={work}", "init", "-input=false", "-no-color", "-lockfile=readonly"], check=True)
    try:
        terraform("apply", "initial", "-auto-approve")
        terraform("plan", "initial", "-detailed-exitcode")
        api("POST", f"/datasets/{dataset}/tables/items/insertAll", {"rows": [{"json": {"id": -1, "name": "a"}}, {"json": {"id": 1, "name": "b"}}]})
        check_view([-1, 1])
        routine = api("POST", "/queries", {"query": f"SELECT `e2e.{dataset}.double_value`(21) AS n"})
        assert routine["rows"][0]["f"][0]["v"] == "42"
        terraform("apply", "updated", "-auto-approve")
        terraform("plan", "updated", "-detailed-exitcode")
        check_view([1])
        routine = api("POST", "/queries", {"query": f"SELECT `e2e.{dataset}.double_value`(21) AS n"})
        assert routine["rows"][0]["f"][0]["v"] == "63"
        access = api("GET", f"/datasets/{dataset}")["access"]
        assert any(a.get("userByEmail") == "reader@example.com" and a.get("role") == "READER" for a in access)
        table = api("GET", f"/datasets/{dataset}/tables/items")
        assert table["description"] == "updated"
        assert [field["name"] for field in table["schema"]["fields"]] == ["id", "name", "extra"]
    finally:
        terraform("destroy", "updated", "-auto-approve")
    try:
        api("GET", f"/datasets/{dataset}")
    except urllib.error.HTTPError as error:
        assert error.code == 404
    else:
        raise AssertionError("Terraform destroy left the dataset behind")
print("Terraform E2E passed")
