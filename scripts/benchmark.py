import argparse
import contextlib
import http.client
import json
import math
import pathlib
import re
import shlex
import statistics
import subprocess
import time
import uuid
from decimal import Decimal, localcontext, ROUND_HALF_UP
from time import perf_counter_ns


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True, timeout=90).strip()


class Server:
    def req(self, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        start = perf_counter_ns()
        self.http.request(
            "POST" if data else "GET",
            "/bigquery/v2/projects/e2e" + path,
            data,
            {"Content-Type": "application/json"},
        )
        response = self.http.getresponse()
        raw = response.read()
        elapsed = (perf_counter_ns() - start) / 1e6
        if response.status >= 400:
            raise ValueError((response.status, raw[:360]))
        result = json.loads(raw or b"{}")
        if result.get("errors") or result.get("insertErrors") or result.get("status", {}).get("errorResult"):
            raise ValueError(str(result)[:350])
        return result, elapsed

    def memory(self):
        current, peak = docker(
            "exec",
            self.name,
            "cat",
            "/sys/fs/cgroup/memory.current",
            "/sys/fs/cgroup/memory.peak",
        ).splitlines()
        status = docker("exec", self.name, "cat", "/proc/1/status")
        proc = dict(line.split(":", 1) for line in status.splitlines() if ":" in line)
        return {
            "container_mib": int(current) / 2**20,
            "container_peak_mib": int(peak) / 2**20,
            "rss_mib": int(proc["VmRSS"].split()[0]) / 1024,
            "rss_peak_mib": int(proc["VmHWM"].split()[0]) / 1024,
        }

    def query(self, sql, **options):
        result, elapsed = self.req(
            "/queries", {"query": sql, "useLegacySql": False, "useQueryCache": False, **options}
        )
        if not result.get("jobComplete"):
            raise ValueError(f"incomplete query: {result}")
        return [[Decimal(cell["v"]) for cell in row["f"]] for row in result.get("rows", [])], elapsed


@contextlib.contextmanager
def start(command, port):
    server = Server()
    server.name = "bq-bench-" + uuid.uuid4().hex[:10]
    try:
        docker(
            "run",
            "-d",
            "--cpus=2",
            "--memory=2g",
            "--memory-swap=2g",
            "--name",
            server.name,
            "-p",
            f"127.0.0.1::{port}",
            *command,
        )
        host_port = int(docker("port", server.name, f"{port}/tcp").split(":")[-1])
        for _ in range(300):
            server.http = http.client.HTTPConnection("127.0.0.1", host_port, timeout=30)
            try:
                server.req("/datasets")
                break
            except (OSError, http.client.HTTPException):
                server.http.close()
                time.sleep(0.1)
        else:
            raise RuntimeError(docker("logs", "--tail=5", server.name))
        yield server
    finally:
        if hasattr(server, "http"):
            server.http.close()
        subprocess.run(
            ["docker", "rm", "-f", server.name],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=90,
            check=False,
        )


def profile(command, port, args):
    batches = args.batches
    with start(command, port) as server:
        result = {
            "image_id": docker("inspect", "-f", "{{.Image}}", server.name),
            "memory": {"idle": server.memory()},
        }
        dataset = {"projectId": "e2e", "datasetId": "bench"}
        base = "/datasets/bench/tables"
        server.req("/datasets", {"datasetReference": dataset, "location": "US"})
        server.req(
            base,
            {
                "tableReference": dict(dataset, tableId="events"),
                "schema": {
                    "fields": [
                        {"name": "id", "type": "INTEGER"},
                        {"name": "k", "type": "STRING"},
                    ]
                },
            },
        )
        samples = {"insert": []}
        size = batches * 1000
        for offset in range(0, size, 1000):
            _, elapsed = server.req(
                base + "/events/insertAll",
                {"rows": [{"json": {"id": i, "k": str(i % 8)}} for i in range(offset, offset + 1000)]},
            )
            samples["insert"].append(elapsed)
        result["memory"]["loaded"] = server.memory()
        table = "`e2e.bench.events`"
        point = size // 2
        queries = {
            "constant": ("SELECT 42 AS answer", [[42]]),
            "aggregate": (
                f"SELECT k,COUNT(*) AS n,SUM(id) AS total FROM {table} GROUP BY k ORDER BY k",
                [[k, len(range(k, size, 8)), sum(range(k, size, 8))] for k in range(8)],
            ),
            "point": (f"SELECT id FROM {table} WHERE id = {point}", [[point]]),
            "parameter": (f"SELECT id FROM {table} WHERE id = @id", [[point]]),
            "cte": (
                f"WITH ranked AS (SELECT k,id,ROW_NUMBER() OVER (PARTITION BY k ORDER BY id DESC) AS rn FROM {table}) SELECT k,SUM(id) AS total FROM ranked WHERE rn <= 3 GROUP BY k ORDER BY k",
                [[k, sum(range(k, size, 8)[-3:])] for k in range(8)],
            ),
        }
        if args.join:
            queries["join"] = (
                f"SELECT SUM(b.id) AS total FROM {table} a JOIN {table} b ON a.id = b.id",
                [[size * (size - 1) // 2]],
            )
        if args.types:
            queries["bignumeric"] = (
                "SELECT @n * 2 AS product, @n / 2 AS ratio, DIV(@n, 2) AS whole, MOD(@n, 2) AS remainder",
                [[Decimal("200000000000000000000000000000000000001"),
                  Decimal("50000000000000000000000000000000000000.25"),
                  Decimal("50000000000000000000000000000000000000"), Decimal("0.5")]],
            )
            with localcontext() as ctx:
                ctx.prec = 90
                value = Decimal("100000000000000000000000000000000000000.5")
                expr = "@n"
                for _ in range(6):
                    expr = f"({expr} * 2 + 1) / 3"
                    value = ((value * 2 + 1) / 3).quantize(Decimal("1e-38"), rounding=ROUND_HALF_UP)
                queries["bignumeric_chain"] = (f"SELECT {expr} AS value", [[value]])
            queries["decimal_sum"] = (
                f"SELECT SUM(BIGNUMERIC '0.125' * id) AS total FROM {table}",
                [[Decimal(size * (size - 1)) / 16]],
            )
            queries["struct"] = (
                f"SELECT COUNT(*) AS n FROM {table} WHERE "
                "STRUCT(id AS x, STRUCT(k AS s) AS y) = STRUCT(id AS a, STRUCT(k AS t) AS b)",
                [[size]],
            )
        if args.layout:
            for name, clause in [
                ("plain", ""),
                ("clustered", "CLUSTER BY shard"),
                ("partitioned", "PARTITION BY RANGE_BUCKET(shard, GENERATE_ARRAY(0, 1000, 10))"),
            ]:
                dest = f"`e2e.bench.{name}`"
                _, build = server.query(
                    f"CREATE TABLE {dest} {clause} AS SELECT id, MOD(id, 1000) AS shard FROM {table}"
                )
                samples[name + "_build"] = [build]
                queries[name + "_filter"] = (
                    f"SELECT SUM(id) AS total FROM {dest} WHERE shard BETWEEN 240 AND 249",
                    [[sum(sum(range(k, size, 1000)) for k in range(240, 250))]],
                )
        for case, (sql, expected) in queries.items():
            samples[case] = []
            options = {}
            if case == "parameter":
                options = {
                    "parameterMode": "NAMED",
                    "queryParameters": [
                        {"name": "id", "parameterType": {"type": "INT64"}, "parameterValue": {"value": str(point)}}
                    ],
                }
            elif case in ("bignumeric", "bignumeric_chain"):
                options = {
                    "parameterMode": "NAMED",
                    "queryParameters": [{
                        "name": "n", "parameterType": {"type": "BIGNUMERIC"},
                        "parameterValue": {"value": "100000000000000000000000000000000000000.5"},
                    }],
                }
            for i in range(args.iterations + 3):
                rows, elapsed = server.query(sql, **options)
                if rows != expected:
                    raise ValueError(f"{case}: expected {expected}, got {rows}")
                if i >= 3:
                    samples[case].append(elapsed)
        result["memory"]["end"] = server.memory()
        result["samples_ms"] = samples
        result["latency"] = {
            name: {
                "median_ms": statistics.median(values),
                "p95_ms": sorted(values)[math.ceil(0.95 * len(values)) - 1],
            }
            for name, values in samples.items()
        }
        return result


def main():
    parser = argparse.ArgumentParser(description="Compare BigQuery-compatible Docker images")
    parser.add_argument("--image", action="append", required=True, help="label=IMAGE [ARG ...]")
    parser.add_argument(
        "--port",
        action="append",
        default=[],
        help="label=container-port (default 9050)",
    )
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--iterations", type=int, default=20)
    parser.add_argument("--batches", type=int, default=10, help="number of 1000-row insert batches")
    parser.add_argument("--join", action="store_true", help="include a full self-join on unique keys")
    parser.add_argument("--types", action="store_true", help="check exact BIGNUMERIC and nested STRUCT equality")
    parser.add_argument("--layout", action="store_true", help="measure CTAS and selective scans by table layout")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    if min(args.rounds, args.iterations, args.batches) < 1:
        parser.error("rounds, iterations and batches must be positive")
    images = {}
    for item in args.image:
        label, sep, command = item.partition("=")
        if (
            not sep
            or not re.fullmatch(r"[A-Za-z0-9_-]+", label)
            or label in images
            or not shlex.split(command)
        ):
            parser.error("images require distinct safe labels and nonempty commands")
        images[label] = shlex.split(command)
    ports = dict.fromkeys(images, 9050)
    seen_ports = set()
    for item in args.port:
        label, sep, port = item.partition("=")
        if (
            not sep
            or label not in images
            or label in seen_ports
            or not port.isdigit()
            or not 1 <= int(port) <= 65535
        ):
            parser.error("ports must be unique label=port entries for configured images")
        ports[label] = int(port)
        seen_ports.add(label)
    trials = {label: [] for label in images}
    labels = list(images)
    for round_no in range(args.rounds):
        offset = round_no % len(labels)
        for label in labels[offset:] + labels[:offset]:
            trial = profile(images[label], ports[label], args)
            trials[label].append(trial)
            print(
                f"{label} trial {round_no + 1}: {json.dumps(trial['latency'])}",
                flush=True,
            )
    baseline = labels[0]
    aggregate = {}
    for label in labels:
        latency = {
            case: statistics.median(t["latency"][case]["median_ms"] for t in trials[label])
            for case in trials[label][0]["latency"]
        }
        memory = {
            key: statistics.median(
                max(point[key] for point in t["memory"].values())
                if key.endswith("_peak_mib")
                else t["memory"]["end"][key]
                for t in trials[label]
            )
            for key in trials[label][0]["memory"]["end"]
        }
        aggregate[label] = {"median_ms": latency, "memory_mib": memory}
    base = aggregate[baseline]
    for label in labels:
        entry = aggregate[label]
        entry["speedup_vs_first"] = {
            case: base["median_ms"][case] / value for case, value in entry["median_ms"].items()
        }
        entry["memory_diff_vs_first"] = {
            key: {
                "mib": value - base["memory_mib"][key],
                "percent": (value / base["memory_mib"][key] - 1) * 100,
            }
            for key, value in entry["memory_mib"].items()
        }
    report = {
        "config": {
            "images": images,
            "ports": ports,
            "rounds": args.rounds,
            "iterations": args.iterations,
            "batches": args.batches,
            "join": args.join,
            "types": args.types,
            "layout": args.layout,
        },
        "baseline": baseline,
        "aggregate": aggregate,
        "trials": trials,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(aggregate, indent=2))


if __name__ == "__main__":
    main()
