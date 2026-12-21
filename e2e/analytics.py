import os
import datetime
import decimal
import uuid

from google.api_core.client_options import ClientOptions
from google.api_core.exceptions import BadRequest
from google.auth.credentials import AnonymousCredentials
from google.cloud import bigquery

import analytical_workloads
import script_workloads
import warehouse_workloads

project = "e2e"
dataset_id = "analytics_" + uuid.uuid4().hex
client = bigquery.Client(
    project=project,
    credentials=AnonymousCredentials(),
    client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")),
)
dataset = client.create_dataset(bigquery.Dataset(f"{project}.{dataset_id}"))
table_id = f"{project}.{dataset_id}.events"
try:
    schema = [
        bigquery.SchemaField("id", "INTEGER"),
        bigquery.SchemaField("tags", "STRING", mode="REPEATED"),
        bigquery.SchemaField("profile", "RECORD", fields=[bigquery.SchemaField("city", "STRING"), bigquery.SchemaField("age", "INTEGER")]),
        bigquery.SchemaField("items", "RECORD", mode="REPEATED", fields=[bigquery.SchemaField("sku", "STRING"), bigquery.SchemaField("qty", "INTEGER")]),
    ]
    table = client.create_table(bigquery.Table(table_id, schema=schema))
    assert not client.insert_rows_json(table, [{"id": 1, "tags": ["a", "b"], "profile": {"city": "Haifa", "age": 5}, "items": [{"sku": "x", "qty": 2}]}])
    row = next(iter(client.list_rows(table)))
    assert row.tags == ["a", "b"] and row.profile["city"] == "Haifa" and row["items"][0]["qty"] == 2
    config = bigquery.QueryJobConfig(query_parameters=[bigquery.ArrayQueryParameter("ids", "INT64", [1, 2])])
    rows = list(client.query("SELECT x FROM UNNEST(@ids) AS x ORDER BY x", job_config=config).result())
    assert [row.x for row in rows] == [1, 2]
    rows = list(client.query(f"SELECT tag FROM `{table_id}` CROSS JOIN UNNEST(tags) AS tag ORDER BY tag").result())
    assert [row.tag for row in rows] == ["a", "b"]
    struct = bigquery.StructQueryParameter("p", bigquery.ScalarQueryParameter("id", "INT64", 7), bigquery.ScalarQueryParameter("name", "STRING", "Ada"))
    other_project = bigquery.Client(project="another", credentials=AnonymousCredentials(), client_options=ClientOptions(api_endpoint=os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050")))
    config = bigquery.QueryJobConfig(default_dataset=f"{project}.{dataset_id}", query_parameters=[struct])
    result = list(other_project.query("SELECT @p.id AS id, @p.name AS name, REGEXP_CONTAINS('a1', r'\\d+') AS ok FROM events -- @ignored\n", job_config=config).result())
    assert [(row.id, row.name, row.ok) for row in result] == [(7, "Ada", True)]
    typed = bigquery.QueryJobConfig(query_parameters=[
        bigquery.ScalarQueryParameter("n", "NUMERIC", decimal.Decimal("12345678901234567890.123456789")),
        bigquery.ScalarQueryParameter("b", "BYTES", b"\x00\x01\x02"),
        bigquery.ScalarQueryParameter("ts", "TIMESTAMP", datetime.datetime(2024, 2, 29, 12, 34, 56, tzinfo=datetime.timezone.utc)),
        bigquery.ScalarQueryParameter("nil", "INT64", None),
        bigquery.ArrayQueryParameter("arr", "INT64", [1, None, 3]),
    ])
    row = next(iter(client.query('SELECT @n AS n, @b AS b, @ts AS ts, @nil AS nil, (SELECT COUNTIF(x IS NULL) FROM UNNEST(@arr) AS x) AS nulls, "hello" AS text', job_config=typed).result()))
    assert row.n == decimal.Decimal("12345678901234567890.123456789")
    assert row.b == b"\x00\x01\x02" and row.ts == datetime.datetime(2024, 2, 29, 12, 34, 56, tzinfo=datetime.timezone.utc)
    assert row.nil is None and row.nulls == 1 and row.text == "hello"
    exact = decimal.Decimal("12345678901234567890123456789012345678.12345678901234567890123456789012345678")
    day = datetime.date(2024, 2, 29)
    stamp = datetime.datetime(2024, 2, 29, 2, 3, 4, 123456, datetime.timezone.utc)
    parameters = [
        bigquery.ScalarQueryParameter("n", "BIGNUMERIC", exact),
        bigquery.ArrayQueryParameter("arr", "BIGNUMERIC", [exact, -decimal.Decimal("0.00001")]),
        bigquery.ScalarQueryParameter("span", "INTERVAL", "1-2 3 4:5:6.000007"),
        bigquery.RangeQueryParameter("DATE", day, None, name="days"),
        bigquery.RangeQueryParameter("TIMESTAMP", None, stamp, name="times"),
    ]
    result = client.query(
        "SELECT @n AS n, @arr AS arr, @span AS span, @days AS days, @times AS times",
        job_config=bigquery.QueryJobConfig(query_parameters=parameters),
    ).result()
    row = next(iter(result))
    assert row.n == exact and row.arr == [exact, decimal.Decimal("-0.00001")]
    assert (row.span.years, row.span.months, row.span.days, row.span.microseconds) == (1, 2, 3, 7)
    assert row.days == {"start": day, "end": None}
    assert row.times == {"start": None, "end": stamp}
    with decimal.localcontext() as context:
        context.prec = 90
        job = bigquery.QueryJobConfig(query_parameters=parameters[:1])
        row = next(iter(client.query(
            "SELECT @n * 2 AS product, @n / 3 AS ratio, DIV(@n, 2) AS whole, "
            "MOD(@n, 2) AS remainder, SAFE_DIVIDE(@n, 0) AS invalid, "
            "SAFE_MULTIPLY(@n, 1000) AS overflow, "
            "CAST('1.000000000000000000000000000000000000005' AS BIGNUMERIC) AS rounded",
            job_config=job,
        ).result()))
        assert row.product == exact * 2
        assert row.ratio == (exact / 3).quantize(decimal.Decimal("1e-38"), rounding=decimal.ROUND_HALF_UP)
        assert row.whole == exact // 2 and row.remainder == exact % 2
        assert row.invalid is None and row.overflow is None
        assert row.rounded == decimal.Decimal("1.00000000000000000000000000000000000001")
        money = client.create_table(bigquery.Table(
            f"{project}.{dataset_id}.money", schema=[bigquery.SchemaField("amount", "BIGNUMERIC")]
        ))
        assert not client.insert_rows_json(money, [{"amount": str(exact)}, {"amount": None}])
        assert [r.amount for r in client.list_rows(money)] == [exact, None]
        result = client.query(
            f"SELECT amount * 2 AS doubled FROM `{money.full_table_id.replace(':', '.')}` WHERE amount IS NOT NULL"
        ).result()
        assert [r.doubled for r in result] == [exact * 2]
    prefix = f"{project}.{dataset_id}.daily_"
    for year in (2024, 2025):
        shard = f"{prefix}{year}"
        client.query(
            f"CREATE TABLE `{shard}` PARTITION BY dt CLUSTER BY id "
            f"AS SELECT DATE '{year}-03-01' AS dt, {year} AS id"
        ).result()
        metadata = client.get_table(shard)
        assert metadata.time_partitioning.field == "dt"
        assert metadata.clustering_fields == ["id"]
    suffix = bigquery.ScalarQueryParameter("suffix", "STRING", "2025")
    rows = client.query(
        f"SELECT *, _TABLE_SUFFIX AS shard FROM `{prefix}*` WHERE _TABLE_SUFFIX = @suffix",
        job_config=bigquery.QueryJobConfig(query_parameters=[suffix]),
    ).result()
    assert [tuple(r.values()) for r in rows] == [(datetime.date(2025, 3, 1), 2025, "2025")]
    rollup = f"{project}.{dataset_id}.rollup"
    definition = "(dt DATE, id INT64, measure STRUCT<revenue INT64, cost INT64>, rolling INT64) PARTITION BY dt CLUSTER BY id"
    client.query(f"""CREATE TABLE `{rollup}` {definition} AS
        WITH raw AS (
          SELECT DATE '2024-01-01' AS dt, 1 AS id, 10 AS revenue, 1 AS cost UNION ALL
          SELECT DATE '2024-01-02', 2, 20, 2
        )
        SELECT dt, id, STRUCT(revenue AS cost, cost AS revenue),
          SUM(revenue) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)
        FROM raw""").result()
    client.query(f"""CREATE OR REPLACE TABLE `{rollup}` {definition} AS
        WITH previous AS (SELECT * FROM `{rollup}`)
        SELECT dt, id, STRUCT(measure.revenue + 1 AS cost, measure.cost AS revenue), rolling + 1
        FROM previous""").result()
    table = client.get_table(rollup)
    assert [(f.name, f.field_type) for f in table.schema] == [("dt", "DATE"), ("id", "INTEGER"), ("measure", "RECORD"), ("rolling", "INTEGER")]
    assert [(f.name, f.field_type) for f in table.schema[2].fields] == [("revenue", "INTEGER"), ("cost", "INTEGER")]
    assert table.time_partitioning.field == "dt" and table.clustering_fields == ["id"]
    rows = client.query(f"SELECT * FROM `{rollup}` ORDER BY id").result()
    assert [(r.dt, r.id, r.measure["revenue"], r.measure["cost"], r.rolling) for r in rows] == [
        (datetime.date(2024, 1, 1), 1, 11, 1, 11), (datetime.date(2024, 1, 2), 2, 21, 2, 31)
    ]
    row = next(iter(client.query(
        "SELECT STRUCT(1 AS i, NULL AS j) = STRUCT(1 AS a, 2 AS b) AS unknown, "
        "STRUCT(1 AS i, NULL AS j) != STRUCT(0 AS a, NULL AS b) AS different"
    ).result()))
    assert row.unknown is None and row.different is True
    cycle = f"{project}.{dataset_id}.cycle"
    for _ in range(2):
        client.query(f"CREATE TABLE `{cycle}` (id INT64)").result()
        client.query(f"DROP TABLE `{cycle}`").result()
    try:
        client.query(
            f"CREATE TABLE `{cycle}` (id INT64); INSERT INTO `{cycle}` VALUES (42); SELECT * FROM missing"
        ).result()
    except BadRequest:
        assert [row.id for row in client.list_rows(cycle)] == [42]
    else:
        raise AssertionError("missing table should fail the last statement")
    target = f"{project}.{dataset_id}.target"
    source = f"{project}.{dataset_id}.source"
    for name in (target, source):
        client.query(f"CREATE TABLE IF NOT EXISTS `{name}` (id INT64, value STRING)").result()
    job = client.query(f"INSERT INTO `{target}` VALUES (1, 'old')")
    job.result()
    assert job.num_dml_affected_rows == 1
    client.query(f"INSERT INTO `{source}` VALUES (1, 'new'), (2, 'added')").result()
    job = client.query(f"MERGE INTO `{target}` AS t USING `{source}` AS s ON t.id = s.id WHEN MATCHED THEN UPDATE SET value = s.value WHEN NOT MATCHED THEN INSERT (id, value) VALUES (s.id, s.value)")
    job.result()
    assert job.num_dml_affected_rows == 2
    assert [(row.id, row.value) for row in client.query(f"SELECT * FROM `{target}` ORDER BY id").result()] == [(1, "new"), (2, "added")]
    job = client.query(f"DELETE FROM `{target}` WHERE id = 2")
    job.result()
    assert job.num_dml_affected_rows == 1
    for module in (analytical_workloads, warehouse_workloads, script_workloads):
        module.run(client, f"{project}.{dataset_id}")
    print("Python analytics E2E passed")
finally:
    client.delete_dataset(dataset.reference, delete_contents=True, not_found_ok=True)
