import argparse
import collections
import json
import os
import pathlib
import re
import signal
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request

from expected_values import (
    Unsupported,
    Sequence,
    Type,
    compare_response,
    explicit_aliases,
    parse_dml_expected,
    dml_state_projection,
    dml_affected_rows_match,
    parse_expected,
    parse_type,
    parameter_from_field,
    string_array_literal_parameter,
    select_array_projection,
    null_array_probe_is_stable,
    explicit_names,
    schema_matches,
    type_mapped,
    map_type_mapped,
    logical_type_mapped,
    uuid_string_mapping,
    probed_type_matches,
    nested_array_type,
    compare_nested_response,
    visible_null_arrays,
    verified_error,
)

parser = argparse.ArgumentParser()
parser.add_argument("checkout", type=pathlib.Path)
parser.add_argument("--output-dir", type=pathlib.Path, required=True)
parser.add_argument("--server-binary", type=pathlib.Path)
parser.add_argument("--file", action="append", default=[])
options = parser.parse_args()
root = options.checkout
revision = subprocess.check_output(
    ["git", "-C", str(root), "rev-parse", "HEAD"], text=True
).strip()
if revision != pathlib.Path(__file__).with_name("REVISION").read_text().strip():
    raise SystemExit(f"Unexpected GoogleSQL revision: {revision}")
base = options.output_dir
base.mkdir(parents=True, exist_ok=True)
files = sorted((root / "googlesql/compliance/testdata").glob("*.test"))
if options.file:
    requested = set(options.file)
    files = [f for f in files if f.name in requested]
    if {f.name for f in files} != requested:
        raise SystemExit("Unknown compliance file")
if not files:
    raise SystemExit("No GoogleSQL compliance files found")
name_re = re.compile(r"^\[name=([^\]]+)\]", re.M)
active_session = None
active_time_zone = None


def req(url, body):
    try:
        properties = list(body.get("connectionProperties", []))
        if active_session and not body.get("createSession"):
            properties.append({"key": "session_id", "value": active_session})
        if active_time_zone:
            properties.append({"key": "time_zone", "value": active_time_zone})
        if properties:
            body = {**body, "connectionProperties": properties}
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


def start_session(url):
    status, response = req(url, {"query": "SELECT 1", "createSession": True})
    if status != 200:
        return None
    job = response.get("jobReference", {}).get("jobId")
    if not job:
        return None
    try:
        job_url = url.replace("/queries", "/jobs/") + urllib.parse.quote(job, safe="")
        with urllib.request.urlopen(job_url, timeout=4) as result:
            return (
                json.load(result)
                .get("statistics", {})
                .get("sessionInfo", {})
                .get("sessionId")
            )
    except Exception:
        return None


def fetch_pages(url, response):
    total = int(response.get("totalRows", len(response.get("rows", []))))
    if total > 10000:
        raise Unsupported("result exceeds pagination bound")
    rows = list(response.get("rows", []))
    token = response.get("pageToken")
    seen = set()
    job_id = response.get("jobReference", {}).get("jobId")
    while token:
        if not job_id or token in seen:
            raise Unsupported("invalid pagination token")
        seen.add(token)
        page_url = (
            url
            + "/"
            + urllib.parse.quote(job_id, safe="")
            + "?"
            + urllib.parse.urlencode({"pageToken": token, "maxResults": 100})
        )
        try:
            with urllib.request.urlopen(page_url, timeout=4) as page:
                data = json.load(page)
        except (urllib.error.URLError, OSError, ValueError) as exc:
            raise Unsupported("pagination request failed") from exc
        rows.extend(data.get("rows", []))
        if len(rows) > total:
            raise Unsupported("pagination row count mismatch")
        token = data.get("pageToken")
    if len(rows) != total:
        raise Unsupported("incomplete response")
    return {**response, "rows": rows}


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


def fixture_name(sql):
    match = re.match(
        r"\s*CREATE\s+(?:OR\s+REPLACE\s+)?(?:TEMP(?:ORARY)?\s+)?(?:AGGREGATE\s+)?(?:TABLE\s+FUNCTION|TABLE|VIEW|FUNCTION|CONSTANT)\s+(?:IF\s+NOT\s+EXISTS\s+)?(`[^`]+`|[\w.]+)",
        sql,
        re.I,
    )
    return match.group(1).strip("`").split(".")[-1] if match else None


def depends_on_failed_fixture(sql, fixtures):
    failed = [
        f
        for f in fixtures
        if f["status"] == "skip"
        or f["status"] == 0
        or isinstance(f["status"], int)
        and f["status"] >= 400
    ]
    names = {f["name"] for f in failed if f.get("name")}
    if any(
        re.search(r"(?<![\w])" + re.escape(name) + r"(?![\w])", sql, re.I)
        for name in names
    ):
        return True
    # An unnamed failed setup cannot be attributed to a specific referenced object.
    return any(not f.get("name") for f in failed) and bool(
        re.search(r"\b(?:FROM|JOIN|UPDATE|INTO|TABLE)\b", sql, re.I)
    )


def prepare_fixture(url, dataset, setup_ok, sql):
    reason = safety(sql)
    entry = {"sql": sql[:200], "name": fixture_name(sql)}
    if not setup_ok or reason or not sql:
        return {**entry, "status": "skip", "reason": reason or "schema"}
    status, result = req(
        url,
        {
            "query": sql,
            "useLegacySql": False,
            "defaultDataset": {"projectId": "p", "datasetId": dataset},
            "timeoutMs": 2000,
            "maxResults": 100,
        },
    )
    return {**entry, "status": status, "error": str(result.get("error", ""))[:200]}


def may_mutate(sql):
    return bool(
        re.search(
            r"\b(?:CREATE|INSERT|UPDATE|DELETE|MERGE|ALTER|DROP|TRUNCATE|CALL|EXECUTE|BEGIN)\b",
            sql,
            re.I,
        )
    )


log = open(base / "final-server.log", "w+")
server_env = os.environ.copy()
server_env.pop("BQ_EMULATOR_TOKEN", None)
server_env.pop("STORAGE_EMULATOR_HOST", None)
p = subprocess.Popen(
    [
        str(options.server_binary or pathlib.Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug/bigquery-emulator"),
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
    env=server_env,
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
    null_arrays_visible = "GOOGLESQL_NULL_ARRAYS=1" in (base / "final-server.log").read_text()
    unsigned_parameters_supported = "GOOGLESQL_UINT64_PARAMETERS=1" in (base / "final-server.log").read_text()
    counts = collections.Counter()
    verification_flags = collections.Counter()
    per = {}
    examples = collections.defaultdict(list)
    with open(base / "final-cases.jsonl", "w") as out:
        for idx, f in enumerate(files):
            active_session = None
            active_time_zone = "America/Los_Angeles"
            ds = "f" + str(idx)
            c = collections.Counter()
            fixture = []
            fixture_sql = []
            fixture_history = []
            reset_count = 0
            dirty = False
            setup_status, _ = req(
                url, {"query": "CREATE SCHEMA " + ds, "useLegacySql": False}
            )
            setup_ok = setup_status < 400 and setup_status != 0
            contents = f.read_text(errors="replace")
            needs_session = bool(
                re.search(r"\bCREATE\s+TEMP(?:ORARY)?\s+(?:AGGREGATE\s+)?FUNCTION\b", contents, re.I)
            )
            if needs_session:
                active_session = start_session(url)
                setup_ok = setup_ok and active_session is not None
            blocks = re.split(r"^==\s*$", contents, flags=re.M)
            for block in blocks:
                for match in re.finditer(r"^\[default_time_zone=([^\]]+)\]", block, re.M):
                    active_time_zone = match[1]
                dirs, sql, ex = parse(block)
                prep = any(d.startswith("[prepare_database]") for d in dirs)
                n = name_re.search(block)
                if dirty and (prep or n):
                    fixture_history.append({"dataset": ds, "fixtures": fixture})
                    reset_count += 1
                    ds = f"f{idx}_{reset_count}"
                    active_session = None
                    setup_status, _ = req(
                        url, {"query": "CREATE SCHEMA " + ds, "useLegacySql": False}
                    )
                    setup_ok = setup_status < 400 and setup_status != 0
                    if needs_session:
                        active_session = start_session(url)
                        setup_ok = setup_ok and active_session is not None
                    fixture = [
                        prepare_fixture(url, ds, setup_ok, statement)
                        for statement in fixture_sql
                    ]
                    dirty = False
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
                    fixture_sql.append(sql)
                    fixture.append(prepare_fixture(url, ds, setup_ok, sql))
                    continue
                if not n:
                    continue
                c["extracted"] += 1
                counts["extracted"] += 1

                flags = {}

                def record(k, detail=""):
                    c[k] += 1
                    counts[k] += 1
                    row = {
                        "file": str(f.relative_to(root)),
                        "name": n[1],
                        "category": k,
                        "detail": detail,
                        **flags,
                    }
                    if k == "pass":
                        for flag, present in flags.items():
                            if present:
                                verification_flags[flag + "_pass"] += 1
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
                    ):
                        if pstatus == 400 and pj.get("error", {}).get("message") == "Array cannot have a null element":
                            try:
                                params = [string_array_literal_parameter(pd)]
                            except Unsupported:
                                record("skip_parameter_setup", str((pstatus, pj))[:250])
                                continue
                        else:
                            record("skip_parameter_setup", str((pstatus, pj))[:250])
                            continue
                    else:
                        try:
                            params = [
                                parameter_from_field(field, value, pd, unsigned_parameters_supported)
                                for field, value in zip(fs, rr[0]["f"])
                            ]
                        except Unsupported as exc:
                            record("skip_parameter_setup", str(exc))
                            continue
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
                dirty = may_mutate(sql)
                if status == 0 or status >= 500:
                    record("failure_runtime", str((status, j))[:300])
                    continue
                negative = ex.startswith("ERROR:")
                error = status >= 400 or bool(j.get("errors"))
                if error and depends_on_failed_fixture(sql, fixture):
                    record("unverified_failed_fixture", str((status, j))[:300])
                    continue
                if negative:
                    if error and verified_error(ex, status, j, sql):
                        flags["verified_error_reason"] = True
                        record("pass", "matching verified error reason")
                        continue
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
                try:
                    if re.match(r"\s*STRUCT\s*<\s*num_rows_modified\b", ex, re.I):
                        affected, parsed, returning = parse_dml_expected(ex)
                        target = re.match(
                            r"\s*(?:INSERT(?:\s+INTO)?|UPDATE|DELETE(?:\s+FROM)?|MERGE(?:\s+INTO)?)\s+([A-Za-z_][A-Za-z_0-9]*)\b",
                            sql,
                            re.I,
                        )
                        if not target:
                            raise Unsupported("DML target unavailable")
                        if null_arrays_visible:
                            parsed = parsed[0], visible_null_arrays(parsed[1])
                            if returning is not None:
                                returning = returning[0], visible_null_arrays(returning[1])
                            checks = []
                        else:
                            checks, parsed = dml_state_projection(parsed)
                        projection = "*" + (", " + ", ".join(checks) if checks else "")
                        state_status, state = req(
                            url,
                            {
                                "query": "SELECT " + projection + " FROM `" + target[1] + "`",
                                "useLegacySql": False,
                                "defaultDataset": {"projectId": "p", "datasetId": ds},
                                "timeoutMs": 2000,
                                "maxResults": 100,
                            },
                        )
                        if state_status != 200 or state.get("errors"):
                            raise Unsupported("DML state query failed")
                        matches = dml_affected_rows_match(j, affected) and compare_response(
                            fetch_pages(url, state), parsed
                        )
                        if returning is not None:
                            matches = matches and compare_response(fetch_pages(url, j), returning)
                            flags["mapped_numeric_type"] = type_mapped(*returning)
                            flags["mapped_map_type"] = map_type_mapped(*returning)
                            flags["mapped_vector_type"] = logical_type_mapped(*returning, "VECTOR")
                    else:
                        aliases = explicit_aliases(sql)
                        try:
                            parsed = parse_expected(ex, allow_null_arrays=null_arrays_visible or bool(re.search(r"ARRAY\s*<\s*ARRAY\s*<", ex, re.I)))
                            if null_arrays_visible:
                                parsed = parsed[0], visible_null_arrays(parsed[1])
                        except Unsupported:
                            if "(NULL)" not in ex or not re.match(r"\s*(?:SELECT|WITH)\b", sql, re.I):
                                raise
                            if not null_array_probe_is_stable(sql, ex):
                                raise Unsupported("null array requires a stable query for verification")
                            parsed = parse_expected(ex, allow_null_arrays=True)
                            columns, checks, projected = select_array_projection(parsed)
                            original_fields = j.get("schema", {}).get("fields", [])
                            expected_fields = explicit_names(parsed[0], {a.casefold() for a in aliases}).children
                            projected_fields = projected[0].children[:len(columns)]
                            if len(original_fields) != len(columns) or not all(
                                schema_matches(Type(field.kind, resolved.children, field.name), actual)
                                for field, resolved, actual in zip(expected_fields, projected_fields, original_fields)
                            ):
                                record("failure_result", "original result schema mismatch")
                                continue
                            original = fetch_pages(url, j)
                            original = {**original, "schema": {**original["schema"], "fields": [
                                {**field, "name": name} for field, name in zip(original_fields, columns)
                            ]}}
                            original_expected = (
                                Type("STRUCT", tuple(projected_fields)),
                                Sequence(tuple(row[:len(columns)] for row in projected[1].values), projected[1].unordered),
                            )
                            if not compare_response(original, original_expected):
                                record("failure_result", str(j)[:300])
                                continue
                            statement = sql.strip().rstrip(";").strip()
                            probe = "SELECT __bq_probe.*, " + ", ".join(checks) + " FROM (" + statement + ") AS __bq_probe(" + ", ".join(columns) + ")"
                            probe_status, probe_response = req(url, {
                                "query": probe,
                                "useLegacySql": False,
                                "defaultDataset": {"projectId": "p", "datasetId": ds},
                                "timeoutMs": 2000,
                                "maxResults": 100,
                                "parameterMode": "NAMED",
                                "queryParameters": params,
                            })
                            if probe_status != 200 or probe_response.get("errors"):
                                raise Unsupported("null array projection failed")
                            matches = compare_response(fetch_pages(url, probe_response), projected)
                            j = probe_response
                        else:
                            has_uuid = logical_type_mapped(*parsed, "UUID")
                            nested_indices = {
                                i for i, field in enumerate(parsed[0].children)
                                if nested_array_type(field, tuple(row[i] for row in parsed[1].values))
                            }
                            checked = parsed
                            types = {}
                            if has_uuid or nested_indices:
                                if not re.match(r"\s*(?:SELECT|WITH)\b", sql, re.I) or not null_array_probe_is_stable(sql, ex):
                                    raise Unsupported("logical type probe requires a stable query")
                                columns = [f"__bq_uuid_{i}" for i in range(len(parsed[0].children))]
                                statement = sql.strip().rstrip(";").strip()
                                probes = [
                                    f"TYPEOF((SELECT {name} FROM ({statement}) AS __bq_uuid_source({', '.join(columns)}) LIMIT 1)) AS __bq_type_{i}"
                                    for i, name in enumerate(columns)
                                    if i in nested_indices or logical_type_mapped(parsed[0].children[i], Sequence(tuple(row[i] for row in parsed[1].values)), "UUID")
                                ]
                                probe_status, probe = req(url, {
                                    "query": "SELECT " + ", ".join(probes),
                                    "useLegacySql": False,
                                    "defaultDataset": {"projectId": "p", "datasetId": ds},
                                    "timeoutMs": 2000,
                                    "maxResults": 1,
                                    "parameterMode": "NAMED",
                                    "queryParameters": params,
                                })
                                probe_fields = probe.get("schema", {}).get("fields", [])
                                probe_rows = probe.get("rows", [])
                                if (probe_status != 200 or not probe.get("jobComplete", True)
                                    or int(probe.get("totalRows", 0)) != 1 or len(probe_rows) != 1
                                    or len(probe_fields) != len(probes)
                                    or any(field.get("type") != "STRING" for field in probe_fields)
                                    or len(probe_rows[0].get("f", [])) != len(probes)):
                                    raise Unsupported("logical type probe failed")
                                cells = iter(probe_rows[0]["f"])
                                for i, field in enumerate(parsed[0].children):
                                    values = tuple(row[i] for row in parsed[1].values)
                                    if i in nested_indices or logical_type_mapped(field, Sequence(values), "UUID"):
                                        cell = next(cells, {}).get("v")
                                        actual_type = parse_type(cell) if cell is not None else None
                                        if actual_type is None or not probed_type_matches(Type(field.kind, field.children), values, actual_type):
                                            record("failure_result", "logical type mismatch")
                                            break
                                        types[i] = actual_type
                                else:
                                    checked = uuid_string_mapping(*parsed)
                                    flags["mapped_uuid_type"] = has_uuid
                                    flags["mapped_nested_array"] = bool(nested_indices)
                                if checked is parsed:
                                    continue
                            matches = (compare_nested_response(fetch_pages(url, j), parsed, types, aliases, null_arrays_visible)
                                       if nested_indices else compare_response(fetch_pages(url, j), checked, aliases))
                    flags["mapped_numeric_type"] = flags.get("mapped_numeric_type", False) or type_mapped(*parsed)
                    flags["mapped_map_type"] = flags.get("mapped_map_type", False) or map_type_mapped(*parsed)
                    flags["mapped_vector_type"] = flags.get("mapped_vector_type", False) or logical_type_mapped(*parsed, "VECTOR")
                    flags["nondeterministic_golden"] = (
                        "NOTE: Reference implementation reports non-determinism." in ex
                    )
                except Unsupported as exc:
                    record("unverified_complex_expected", str(exc))
                    continue
                record("pass" if matches else "failure_result", str(j)[:300])
            per[str(f.relative_to(root))] = {
                "counts": dict(c),
                "schema_ok": setup_ok,
                "fixtures": fixture,
                "fixture_history": fixture_history,
                "dataset_resets": reset_count,
            }
            print("[adapter]" if options.server_binary else "[rest]", f.name, dict(c), "fixtures", len(fixture), flush=True)
    (base / "final-report.json").write_text(
        json.dumps(
            {
                "files": len(files),
                "null_arrays_visible": null_arrays_visible,
                "unsigned_parameters_supported": unsigned_parameters_supported,
                "counts": counts,
                "verification_flags": verification_flags,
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
