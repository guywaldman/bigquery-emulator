"""Exercise concurrent writes, namespace isolation, and long queries on a local server."""

import argparse
import json
import math
import os
import statistics
import time
import urllib.parse
import urllib.request
import uuid
from concurrent.futures import ThreadPoolExecutor

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--size", "--rows", type=int, default=1_000, help="rows per iteration")
parser.add_argument("--concurrency", type=int, default=4)
parser.add_argument("--iterations", type=int, default=2)
parser.add_argument("--cte-depth", type=int, default=32)
parser.add_argument(
    "--sql-bytes", type=int, default=4_096, help="length of a verified string literal in the long query"
)
parser.add_argument(
    "--heavy", action="store_true", help="use 100,000 rows, 8 workers, 5 iterations and 128 CTEs"
)
args = parser.parse_args()
if args.heavy:
    args.size, args.concurrency, args.iterations, args.cte_depth, args.sql_bytes = 100_000, 8, 5, 128, 128_000
if min(args.size, args.concurrency, args.iterations, args.cte_depth, args.sql_bytes) < 1:
    parser.error("size, concurrency, iterations, CTE depth and SQL bytes must be positive")
endpoint = os.environ.get("BIGQUERY_ENDPOINT", "http://127.0.0.1:9050").rstrip("/")
url = urllib.parse.urlsplit(endpoint)
if url.scheme != "http" or url.hostname not in {"localhost", "127.0.0.1", "::1"}:
    parser.error("BIGQUERY_ENDPOINT must be a local HTTP endpoint")
base = endpoint + "/bigquery/v2/projects/e2e"
prefix = "stress_" + uuid.uuid4().hex
headers = {"Content-Type": "application/json"}
if token := os.environ.get("BQ_EMULATOR_TOKEN"):
    headers["Authorization"] = "Bearer " + token


def request(method, path, value=None):
    data = None if value is None else json.dumps(value, separators=(",", ":")).encode()
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=60) as response:
        raw = response.read()
        return json.loads(raw) if raw else None


def query(sql):
    response = request("POST", "/queries", {"query": sql, "useLegacySql": False})
    return [[cell["v"] for cell in row["f"]] for row in response.get("rows", [])]


def insert(dataset, values):
    path = f"/datasets/{dataset}/tables/items/insertAll"
    start = time.perf_counter()
    result = request("POST", path, {"rows": [{"json": {"id": i, "value": 3 * i + 7}} for i in values]})
    assert not result.get("insertErrors"), result
    return time.perf_counter() - start


def summary(label, times):
    ordered = sorted(times)
    print(
        f"{label}: n={len(times)}, median={statistics.median(times) * 1000:.2f} ms, p95={ordered[math.ceil(len(ordered) * 0.95) - 1] * 1000:.2f} ms"
    )


datasets = [prefix + "_a", prefix + "_b"]
try:
    for dataset in datasets:
        request("POST", "/datasets", {"datasetReference": {"datasetId": dataset}})
        request(
            "POST",
            f"/datasets/{dataset}/tables",
            {
                "tableReference": {"tableId": "items"},
                "schema": {
                    "fields": [{"name": "id", "type": "INTEGER"}, {"name": "value", "type": "INTEGER"}]
                },
            },
        )
    assert query(f"SELECT COUNT(*) FROM `e2e.{datasets[0]}.items`") == [["0"]]
    insert(datasets[1], [-1])
    timings = []
    start = time.perf_counter()
    with ThreadPoolExecutor(max_workers=args.concurrency) as pool:
        for iteration in range(args.iterations):
            first = iteration * args.size
            chunks = [range(i, min(i + 500, first + args.size)) for i in range(first, first + args.size, 500)]
            timings.extend(pool.map(lambda chunk: insert(datasets[0], chunk), chunks))
    elapsed = time.perf_counter() - start
    total = args.size * args.iterations
    expected_sum = 3 * total * (total - 1) // 2 + 7 * total
    result = query(f"SELECT COUNT(*), COUNT(DISTINCT id), SUM(value) FROM `e2e.{datasets[0]}.items`")
    assert result == [[str(total), str(total), str(expected_sum)]], result

    def read_count(_):
        started = time.perf_counter()
        value = query(f"SELECT COUNT(*) FROM `e2e.{datasets[0]}.items`")
        assert value == [[str(total)]], value
        return time.perf_counter() - started

    with ThreadPoolExecutor(max_workers=args.concurrency) as pool:
        read_timings = list(pool.map(read_count, range(args.concurrency * args.iterations)))
    rows = request("GET", f"/datasets/{datasets[1]}/tables/items/data")
    assert rows["totalRows"] == "1" and rows["rows"][0]["f"][0]["v"] == "-1", rows
    ctes = ["c0 AS (SELECT 1 AS n)"] + [
        f"c{i} AS (SELECT n + 1 AS n FROM c{i - 1})" for i in range(1, args.cte_depth)
    ]
    sql = (
        "WITH "
        + ", ".join(ctes)
        + f" SELECT n, LENGTH('{('x' * args.sql_bytes)}') AS padding FROM c{args.cte_depth - 1}"
    )
    start_query = time.perf_counter()
    result = query(sql)
    query_ms = (time.perf_counter() - start_query) * 1000
    assert result == [[str(args.cte_depth), str(args.sql_bytes)]], result
    print(
        f"inserted {total} rows with {args.concurrency} workers in {elapsed:.3f}s ({total / elapsed:.0f} rows/s)"
    )
    summary("insert requests", timings)
    summary("concurrent reads", read_timings)
    print(f"{args.cte_depth} CTEs ({len(sql)} bytes): {query_ms:.2f} ms")
    keys = range(0, min(total, 200_000), 2)
    sql = f"SELECT SUM(id) FROM `e2e.{datasets[0]}.items` WHERE id IN ({','.join(map(str, keys))})"
    started = time.perf_counter()
    result = query(sql)
    elapsed = time.perf_counter() - started
    assert result == [[str(sum(keys))]], result
    print(f"{len(keys)} IN values ({len(sql)} bytes): {elapsed * 1000:.2f} ms")
finally:
    for dataset in datasets:
        try:
            request("DELETE", f"/datasets/{dataset}?deleteContents=true")
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise
