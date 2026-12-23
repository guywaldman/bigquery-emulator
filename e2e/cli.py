"""Exercise the installed bq CLI against a private in-memory server."""

import json
from pathlib import Path
import subprocess
import tempfile
from uuid import UUID

from run import emulator

VIEW = """
    WITH grouped AS (
      SELECT
        grp,
        user_id,
        COUNT(*) AS event_cnt,
        SUM(amount) AS total_amount,
        AVG(amount) AS avg_amount
      FROM my_dataset.stress_events
      GROUP BY grp, user_id
    )
    SELECT
      a.grp,
      a.user_id,
      a.total_amount,
      RANK() OVER (PARTITION BY a.grp ORDER BY a.total_amount DESC) AS grp_rank
    FROM grouped a
    JOIN grouped b
      ON a.grp = b.grp AND a.user_id = b.user_id
"""

with tempfile.TemporaryDirectory() as tmp, emulator() as env:
    env.pop("PYTHONPATH", None)
    env.update(CLOUDSDK_CONFIG=tmp, CLOUDSDK_CORE_DISABLE_USAGE_REPORTING="1", CLOUDSDK_CORE_DISABLE_PROMPTS="1")

    def bq(*args, fail=False):
        cmd = [
            "bq", "--api", env["BIGQUERY_ENDPOINT"], "--project_id=test-project",
            "--oauth_access_token=local-test-token", "--use_google_auth=false", "--format=json", *args,
        ]
        result = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=60)
        assert (result.returncode != 0) == fail, result.stdout + result.stderr
        return result.stdout + result.stderr if fail else result.stdout

    bq("mk", "my_dataset")
    table = "my_dataset.stress_events"
    bq("mk", "-t", table, "field_1:STRING")
    view = ("mk", "--use_legacy_sql=false", "--view", VIEW, "my_dataset.stress_view")
    error = bq(*view, fail=True)
    assert "Unrecognized name: grp at [4:9]" in error, error
    assert not any(s in error for s in ("Binder Error", "Candidate bindings", "LINE ", "bq_internal")), error
    bq("rm", "-f", "-t", table)
    events = Path(tmp) / "events.csv"
    events.write_text("grp,user_id,amount\na,1,10\na,2,14\na,1,5\n")
    bq("load", "--autodetect", table, str(events))
    bq(*view)
    query = ("query", "--use_legacy_sql=false")
    rows = json.loads(bq(*query, "SELECT * FROM my_dataset.stress_view ORDER BY grp_rank"))
    assert [(r["user_id"], r["total_amount"], r["grp_rank"]) for r in rows] == [("1", "15", "1"), ("2", "14", "2")]
    rows = json.loads(bq(*query, "SELECT x FROM UNNEST(GENERATE_ARRAY(1,1000000)) x ORDER BY RAND()"))
    keys = [int(r["x"]) for r in rows]
    assert len(set(keys)) == len(keys) == 100 and all(1 <= x <= 1_000_000 for x in keys)
    assert keys != sorted(keys)
    rows = json.loads(bq(*query, "SELECT GENERATE_UUID() AS id FROM UNNEST(GENERATE_ARRAY(1, 8))"))
    ids = {UUID(r["id"]) for r in rows}
    assert len(ids) == 8 and all(key.version == 4 for key in ids)
    print("bq CLI passed")
