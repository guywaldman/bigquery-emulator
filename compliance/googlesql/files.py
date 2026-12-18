import argparse
import ast
import collections
import json
import pathlib
import re
import signal
import subprocess
import time
import urllib.error
import urllib.request
from decimal import Decimal

parser = argparse.ArgumentParser()
parser.add_argument("checkout", type=pathlib.Path)
parser.add_argument("--output-dir", type=pathlib.Path, required=True)
options = parser.parse_args()
root = options.checkout
revision = subprocess.check_output(
    ["git", "-C", str(root), "rev-parse", "HEAD"], text=True
).strip()
if revision != "0a80a3b976a6e2e3f892ed615e63ee9c72ea8a3e":
    raise SystemExit(f"Unexpected GoogleSQL revision: {revision}")
base = options.output_dir
base.mkdir(parents=True, exist_ok=True)
files = sorted((root / "googlesql/compliance/testdata").glob("*.test"))
if not files:
    raise SystemExit("No GoogleSQL compliance files found")
name_re = re.compile(r"^\[name=([^\]]+)\]", re.M)


def req(url, body):
    try:
        q = urllib.request.Request(
            url, json.dumps(body).encode(), {"Content-Type": "application/json"}
        )
        with urllib.request.urlopen(q, timeout=4) as x:
            return x.status, json.load(x)
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.load(e)
        except:
            return e.code, {}
    except Exception as e:
        return 0, {"transport": str(e)}


def split_csv(s):
    parts = []
    start = 0
    quote = None
    esc = False
    for i, c in enumerate(s):
        if quote:
            if esc:
                esc = False
            elif c == "\\":
                esc = True
            elif c == quote:
                quote = None
        elif c in "'\"":
            quote = c
        elif c == ",":
            parts.append(s[start:i].strip())
            start = i + 1
    if quote:
        raise ValueError("quote")
    parts.append(s[start:].strip())
    return parts


def expected(s):
    outer_unordered = bool(re.match(r"unknown order:\s*ARRAY<", s.strip(), re.I))
    m = re.fullmatch(
        r"ARRAY<STRUCT<([^<>]+)>>\s*\[(.*?)\]",
        re.sub(r"^(?:unknown|known) order:\s*", "", s.strip(), flags=re.I),
        re.S,
    )
    if not m:
        return None
    typ = []
    for t in split_csv(m[1]):
        t = t.split()[-1].upper()
        if t not in {
            "INT64",
            "UINT64",
            "INT32",
            "UINT32",
            "DOUBLE",
            "FLOAT",
            "BOOL",
            "STRING",
            "NUMERIC",
            "BIGNUMERIC",
            "DATE",
            "TIME",
            "DATETIME",
            "TIMESTAMP",
        }:
            return None
        typ.append(t)
    body = m[2].strip()
    inner_unordered = body.startswith("unknown order:")
    unordered = outer_unordered or inner_unordered
    if inner_unordered:
        body = body[len("unknown order:") :].strip()
    elif body.startswith("known order:"):
        body = body[len("known order:") :].strip()
    rows = []
    if body:
        matches = list(re.finditer(r"\{([^{}]*)\}", body))
        if re.sub(r"\{[^{}]*\}|[,\s]", "", body):
            return None
        for match in matches:
            cells = split_csv(match[1])
            if len(cells) != len(typ):
                return None
            row = []
            for t, x in zip(typ, cells):
                if x == "NULL":
                    row.append(None)
                elif t in ("STRING", "DATE", "TIME", "DATETIME", "TIMESTAMP"):
                    try:
                        if x.startswith(('"', "'")):
                            row.append(ast.literal_eval(x))
                        elif t != "STRING":
                            row.append(x)
                        else:
                            return None
                    except:
                        return None
                elif t == "BOOL":
                    if x.lower() not in ("true", "false"):
                        return None
                    row.append(x.lower() == "true")
                else:
                    try:
                        row.append(Decimal(x))
                    except:
                        return None
            rows.append(row)
    return typ, rows, unordered


def compare(j, e):
    types, rows, unordered = e
    fields = j.get("schema", {}).get("fields", [])
    if len(fields) != len(types):
        return False
    aliases = {
        "INT64": {"INTEGER", "INT64"},
        "INT32": {"INTEGER", "INT64"},
        "UINT32": {"INTEGER", "INT64"},
        "UINT64": {"INTEGER", "INT64"},
        "DOUBLE": {"FLOAT", "FLOAT64"},
        "FLOAT": {"FLOAT", "FLOAT64"},
        "BOOL": {"BOOLEAN", "BOOL"},
    }
    if any(
        f.get("type", "").upper() not in aliases.get(t, {t})
        for f, t in zip(fields, types)
    ):
        return False
    got = []
    for r in j.get("rows", []):
        cells = r.get("f", [])
        if len(cells) != len(types):
            return False
        row = []
        for t, c in zip(types, cells):
            x = c.get("v")
            if x is None:
                row.append(None)
            elif t in ("STRING", "DATE", "TIME", "DATETIME", "TIMESTAMP"):
                row.append(x)
            elif t == "BOOL":
                row.append(str(x).lower() == "true")
            else:
                try:
                    row.append(Decimal(str(x)))
                except:
                    return False
        got.append(row)
    if len(rows) != len(got):
        return False

    def eq(a, b):
        for x, y, t in zip(a, b, types):
            if t in ("FLOAT", "DOUBLE") and x is not None and y is not None:
                if not x.is_finite() or not y.is_finite():
                    if x != y:
                        return False
                elif abs(x - y) > max(Decimal("1e-12"), abs(y) * Decimal("1e-12")):
                    return False
            elif x != y:
                return False
        return True

    if unordered:
        for row in rows:
            for i, r in enumerate(got):
                if eq(r, row):
                    got.pop(i)
                    break
            else:
                return False
        return True
    return all(eq(a, b) for a, b in zip(got, rows))


def parse(block):
    h, *parts = re.split(r"^--\s*$", block, maxsplit=1, flags=re.M)
    # Remove directives including multiline bracket contents; SQL arrays appear after SQL begins.
    lines = h.splitlines()
    ds = []
    body = []
    pending = ""
    started = False
    for l in lines:
        st = l.strip()
        if not started and (pending or st.startswith("[")):
            pending += l + "\n"
            if st.endswith("]"):
                ds.append(pending.strip())
                pending = ""
        elif not started and (not st or st.startswith("#")):
            continue
        else:
            started = True
            body.append(l)
    return ds, "\n".join(body).strip(), parts[0].strip() if parts else ""


def safety(sql):
    # Exclude external interactions and expensive generators while permitting ordinary statements.
    if re.search(
        r"\b(EXTERNAL_QUERY|EXPORT\s+DATA|LOAD\s+DATA|CREATE\s+(?:OR\s+REPLACE\s+)?EXTERNAL|REMOTE\s+FUNCTION|SLEEP)\b",
        sql,
        re.I,
    ):
        return "external_or_unbounded"
    if re.search(r"\b(REPEAT|LPAD|RPAD)\s*\(", sql, re.I) and re.search(
        r"\b[0-9]{5,}\b", sql
    ):
        return "unbounded_string"
    if len(sql) > 30000:
        return "oversized_sql"
    if re.search(
        r"\bGENERATE_(?:ARRAY|DATE_ARRAY|TIMESTAMP_ARRAY)\s*\(", sql, re.I
    ) and (
        re.search(r"\b[0-9]{5,}\b", sql)
        or re.search(r"\b(?:NANOSECOND|MICROSECOND|UNBOUNDED)\b", sql, re.I)
    ):
        return "unbounded_generator"
    if re.search(r"\b(?:gs|https?)://", sql, re.I):
        return "external_uri"
    if not re.match(
        r"^\s*\(*\s*(SELECT|WITH|FROM|TABLE|GRAPH|CREATE|INSERT|UPDATE|DELETE|MERGE|ALTER|DROP|TRUNCATE|ASSERT|BEGIN|DECLARE|SET|CALL|EXPORT)\b",
        sql,
        re.I,
    ):
        return "unsupported_statement"
    return None


log = open(base / "final-server.log", "w+")
p = subprocess.Popen(
    [
        str(pathlib.Path.cwd() / "target/debug/bigquery-emulator"),
        "--port",
        "0",
        "--grpc-port",
        "0",
        "--log-level",
        "info",
        "--export-dir",
        str(base),
    ],
    stdout=log,
    stderr=log,
)
try:
    for _ in range(100):
        time.sleep(0.1)
        log.flush()
        m = re.search(r"REST (http[^\s]+)", (base / "final-server.log").read_text())
        if m:
            break
        if p.poll() != None:
            raise RuntimeError("startup")
    else:
        raise RuntimeError("startup timeout")
    url = m[1] + "/bigquery/v2/projects/p/queries"
    counts = collections.Counter()
    per = {}
    examples = collections.defaultdict(list)
    with open(base / "final-cases.jsonl", "w") as out:
        for idx, f in enumerate(files):
            ds = "f" + str(idx)
            c = collections.Counter()
            fixture = []
            setup_status, _ = req(
                url, {"query": "CREATE SCHEMA " + ds, "useLegacySql": False}
            )
            setup_ok = setup_status < 400 and setup_status != 0
            blocks = re.split(r"^==\s*$", f.read_text(errors="replace"), flags=re.M)
            for block in blocks:
                dirs, sql, ex = parse(block)
                prep = any(d.startswith("[prepare_database]") for d in dirs)
                n = name_re.search(block)
                if prep:
                    if n:
                        c["named_prepare_database"] += 1
                        counts["named_prepare_database"] += 1
                        out.write(
                            json.dumps(
                                {
                                    "file": str(f.relative_to(root)),
                                    "name": n[1],
                                    "category": "named_prepare_database",
                                    "detail": "",
                                }
                            )
                            + "\n"
                        )
                    reason = safety(sql)
                    if not setup_ok or reason or not sql:
                        fixture.append(
                            {
                                "sql": sql[:200],
                                "status": "skip",
                                "reason": reason or "schema",
                            }
                        )
                        continue
                    status, j = req(
                        url,
                        {
                            "query": sql,
                            "useLegacySql": False,
                            "defaultDataset": {"projectId": "p", "datasetId": ds},
                            "timeoutMs": 2000,
                            "maxResults": 100,
                        },
                    )
                    fixture.append(
                        {
                            "sql": sql[:200],
                            "status": status,
                            "error": str(j.get("error", ""))[:200],
                        }
                    )
                    continue
                if not n:
                    continue
                c["extracted"] += 1
                counts["extracted"] += 1

                def record(k, detail=""):
                    c[k] += 1
                    counts[k] += 1
                    row = {
                        "file": str(f.relative_to(root)),
                        "name": n[1],
                        "category": k,
                        "detail": detail,
                    }
                    out.write(json.dumps(row) + "\n")
                    if len(examples[k]) < 4:
                        examples[k].append(row)

                if not setup_ok:
                    record("skip_schema_failure")
                    continue
                if not sql:
                    record("skip_empty")
                    continue
                reason = safety(sql)
                if reason:
                    record("skip_" + reason, sql[:150])
                    continue
                params = []
                pd = next(
                    (
                        d[len("[parameters=") : -1]
                        for d in dirs
                        if d.startswith("[parameters=")
                    ),
                    None,
                )
                if pd is not None:
                    pstatus, pj = req(
                        url,
                        {
                            "query": "SELECT " + pd,
                            "useLegacySql": False,
                            "defaultDataset": {"projectId": "p", "datasetId": ds},
                            "timeoutMs": 2000,
                            "maxResults": 1,
                        },
                    )
                    fs = pj.get("schema", {}).get("fields", [])
                    rr = pj.get("rows", [])
                    if (
                        pstatus != 200
                        or len(rr) != 1
                        or len(fs) != len(rr[0].get("f", []))
                        or any(
                            f.get("type")
                            not in (
                                "INTEGER",
                                "INT64",
                                "FLOAT",
                                "FLOAT64",
                                "BOOLEAN",
                                "BOOL",
                                "STRING",
                                "BYTES",
                                "NUMERIC",
                                "BIGNUMERIC",
                                "DATE",
                                "TIME",
                                "DATETIME",
                                "TIMESTAMP",
                            )
                            for f in fs
                        )
                    ):
                        record("skip_parameter_setup", str((pstatus, pj))[:250])
                        continue
                    params = [
                        {
                            "name": f["name"],
                            "parameterType": {
                                "type": {
                                    "INTEGER": "INT64",
                                    "FLOAT": "FLOAT64",
                                    "BOOLEAN": "BOOL",
                                }.get(f["type"], f["type"])
                            },
                            "parameterValue": {"value": v.get("v")},
                        }
                        for f, v in zip(fs, rr[0]["f"])
                    ]
                elif re.search(r"@\w+", sql):
                    record("skip_parameter_dependency", str(dirs)[:250])
                    continue
                if not ex:
                    record("skip_no_expected")
                    continue
                c["executed"] += 1
                counts["executed"] += 1
                status, j = req(
                    url,
                    {
                        "query": sql,
                        "useLegacySql": False,
                        "defaultDataset": {"projectId": "p", "datasetId": ds},
                        "timeoutMs": 2000,
                        "maxResults": 100,
                        "parameterMode": "NAMED",
                        "queryParameters": params,
                    },
                )
                if status == 0 or status >= 500:
                    record("failure_runtime", str((status, j))[:300])
                    continue
                negative = ex.startswith("ERROR:")
                error = status >= 400 or bool(j.get("errors"))
                failed_setup = any(
                    x["status"] == "skip"
                    or x["status"] == 0
                    or isinstance(x["status"], int)
                    and x["status"] >= 400
                    for x in fixture
                )
                if (
                    error
                    and failed_setup
                    and re.search(r"\b(?:FROM|JOIN|UPDATE|INTO|TABLE)\b", sql, re.I)
                ):
                    record("unverified_failed_fixture", str((status, j))[:300])
                    continue
                if negative:
                    record(
                        "unverified_expected_error"
                        if error
                        else "failure_expected_error",
                        str((status, j))[:300],
                    )
                    continue
                if error:
                    record("failure_query_error", str((status, j))[:300])
                    continue
                parsed = expected(ex)
                if parsed is None:
                    record("unverified_complex_expected", ex[:150])
                    continue
                record("pass" if compare(j, parsed) else "failure_result", str(j)[:300])
            per[str(f.relative_to(root))] = {
                "counts": dict(c),
                "schema_ok": setup_ok,
                "fixtures": fixture,
            }
            print(f.name, dict(c), "fixtures", len(fixture), flush=True)
    (base / "final-report.json").write_text(
        json.dumps(
            {
                "files": len(files),
                "counts": counts,
                "per_file": per,
                "examples": examples,
            },
            indent=2,
        )
    )
finally:
    p.send_signal(signal.SIGINT)
    try:
        p.wait(timeout=5)
    except:
        p.kill()
        p.wait()
    log.close()
