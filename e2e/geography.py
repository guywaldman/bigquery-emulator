# /// script
# dependencies = ["google-cloud-bigquery", "google-auth"]
# ///
import os
import json
import uuid

from google.api_core.client_options import ClientOptions
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery

client = bigquery.Client(
    project="e2e", credentials=AnonymousCredentials(),
    client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")),
)
dataset = client.create_dataset(bigquery.Dataset("e2e.geo_" + uuid.uuid4().hex))
try:
    table_id = f"{dataset.project}.{dataset.dataset_id}.points"
    table = client.create_table(bigquery.Table(table_id, schema=[bigquery.SchemaField("position", "GEOGRAPHY")]))
    assert not client.insert_rows_json(table, [{"position": "POINT (1 0)"}])
    assert next(iter(client.list_rows(table))).position == "POINT (1 0)"
    params = bigquery.QueryJobConfig(query_parameters=[bigquery.ScalarQueryParameter("origin", "GEOGRAPHY", "POINT (0 0)")])
    row = next(iter(client.query(
        f"SELECT ST_X(position) AS x, ST_DISTANCE(position, @origin) AS distance, "
        f"ST_DWITHIN(position, @origin, 120000) AS nearby FROM `{table_id}`", job_config=params,
    ).result()))
    assert row.x == 1.0 and abs(row.distance - 111195.0802) < 0.01 and row.nearby
    row = next(iter(client.query("SELECT ST_ASTEXT(ST_GEOGPOINT(1, 2)) AS wkt, ST_ASGEOJSON(ST_GEOGPOINT(1, 2)) AS geojson").result()))
    assert row.wkt == "POINT (1 2)" and json.loads(row.geojson)["coordinates"] == [1, 2]
    row = next(iter(client.query("SELECT ST_CONTAINS(ST_GEOGFROMTEXT('POLYGON ((0 0,4 0,4 4,0 4,0 0))'), ST_GEOGPOINT(1,1)) AS inside, ST_INTERSECTS(ST_GEOGFROMTEXT('POLYGON ((0 0,4 0,4 4,0 4,0 0))'), ST_GEOGPOINT(0,1)) AS boundary").result()))
    assert row.inside and row.boundary
    print("Python geography E2E passed")
finally:
    client.delete_dataset(dataset.reference, delete_contents=True, not_found_ok=True)
