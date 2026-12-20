import argparse
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument(
    "checkout", type=Path, help="GoogleSQL checkout at the pinned revision"
)
parser.add_argument("--output", type=Path, required=True)
parser.add_argument(
    "--legacy-bytes",
    action="store_true",
    help="reproduce the original baseline literal encoding",
)
parser.add_argument(
    "--upstream-aliases",
    action="store_true",
    help="adapt documented testlib-only names to their SQL overloads",
)
options = parser.parse_args()
revision = subprocess.check_output(
    ["git", "-C", str(options.checkout), "rev-parse", "HEAD"], text=True
).strip()
if revision != Path(__file__).with_name("REVISION").read_text().strip():
    raise SystemExit(f"Unexpected GoogleSQL revision: {revision}")
import base64
import collections
import glob
import importlib.util
import json
import math
import re
import urllib.error
import urllib.request

spec = importlib.util.spec_from_file_location("runner", "e2e/run.py")
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)
files = sorted(
    glob.glob(str(options.checkout / "googlesql/compliance/functions_testlib*.cc"))
)
if not files:
    raise SystemExit("No GoogleSQL function files found")
string = r'"(?:[^"\\\n]|\\["\\nt r])*"'.replace(" r", "r")
num = r"-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?(?:ll|LL)?"
base = rf"(?:{string}|{num}|true|false)"
scalar = rf"(?:{base}|(?:Int64|Double|String|Bytes|Bool)\(\s*{base}\s*\)|Null(?:String|Bytes|Int64|Double|Bool)\(\))"
pat = re.compile(
    rf'\{{\s*"([a-z_][a-z_0-9]*)"\s*,\s*\{{\s*({scalar}(?:\s*,\s*{scalar})*)\s*\}}\s*,\s*({scalar})\s*\}}'
)
comments = re.compile(r'//[^\n]*|/\*[\s\S]*?\*/|"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)*\'')


def remove_comments(s):
    return comments.sub(
        lambda m: (
            m.group() if m.group()[0] in "\"'" else re.sub(r"[^\n]", " ", m.group())
        ),
        s,
    )


def parse(x):
    x = x.strip()
    null = re.fullmatch(r"Null(String|Bytes|Int64|Double|Bool)\(\)", x)
    if null:
        return (
            dict(
                String="STRING",
                Bytes="BYTES",
                Int64="INTEGER",
                Double="FLOAT",
                Bool="BOOLEAN",
            )[null[1]],
            None,
        )
    wrap = re.fullmatch(r"(Int64|Double|String|Bytes|Bool)\(\s*(.*?)\s*\)", x)
    t = wrap[1] if wrap else None
    x = wrap[2] if wrap else x
    if x.startswith('"'):
        v = json.loads(x)
        typ = "STRING"
    elif x in ("true", "false"):
        v = x == "true"
        typ = "BOOLEAN"
    elif re.search(r"[.eE]", x):
        v = float(x)
        typ = "FLOAT"
    else:
        v = int(re.sub(r"[lL]+$", "", x))
        typ = "INTEGER"
    if t:
        typ = {
            "String": "STRING",
            "Bytes": "BYTES",
            "Int64": "INTEGER",
            "Double": "FLOAT",
            "Bool": "BOOLEAN",
        }[t]
    if typ == "FLOAT":
        v = float(v)
    return typ, v


def literal(tv):
    t, v = tv
    sqltype = {
        "INTEGER": "INT64",
        "FLOAT": "FLOAT64",
        "BOOLEAN": "BOOL",
        "STRING": "STRING",
        "BYTES": "BYTES",
    }[t]
    if v is None:
        return "CAST(NULL AS " + sqltype + ")"
    if t in ("STRING", "BYTES"):
        s = (
            "'"
            + v.replace("\\", "\\\\")
            .replace("'", "\\'")
            .replace("\n", "\\n")
            .replace("\r", "\\r")
            .replace("\t", "\\t")
            + "'"
        )
        if t == "BYTES" and not options.legacy_bytes:
            s = (
                "'"
                + "".join(
                    chr(b) if 32 <= b < 127 and b not in (39, 92) else "\\x%02x" % b
                    for b in v.encode("utf-8")
                )
                + "'"
            )
        return ("b" if t == "BYTES" else "") + s
    if t == "BOOLEAN":
        return str(v).upper()
    return ("CAST(" + str(v) + " AS FLOAT64)") if t == "FLOAT" else str(v)


cases = []
parse_failures = []
for f in files:
    src = remove_comments(open(f).read())
    for match in pat.finditer(src):
        try:
            args = [parse(x.group()) for x in re.finditer(scalar, match.group(2))]
            want = parse(match.group(3))
            cases.append(
                dict(
                    file=f.split("/")[-1],
                    line=src.count("\n", 0, match.start()) + 1,
                    function=match.group(1),
                    args=args,
                    expected=want,
                )
            )
        except (ValueError, OverflowError) as exc:
            parse_failures.append(
                {
                    "file": f.split("/")[-1],
                    "line": src.count("\n", 0, match.start()) + 1,
                    "error": str(exc),
                }
            )
print(
    "files",
    len(files),
    "represented",
    len({c["file"] for c in cases}),
    "cases",
    len(cases),
    flush=True,
)
counts = collections.Counter()
with m.server(log_level="info") as (env, proc):
    for c in cases:
        aliases = {
            "lpad_string": "lpad",
            "lpad_bytes": "lpad",
            "rpad_string": "rpad",
            "rpad_bytes": "rpad",
        }
        sql_function = (
            aliases.get(c["function"], c["function"])
            if options.upstream_aliases
            else c["function"]
        )
        c["sql_function"] = sql_function
        if (
            options.upstream_aliases
            and c["function"]
            in ("starts_with_collator", "ends_with_collator", "strpos_with_collator")
            and c["args"][0] == ("STRING", "binary")
        ):
            sql_function = {
                "starts_with_collator": "starts_with",
                "ends_with_collator": "ends_with",
                "strpos_with_collator": "strpos",
            }[c["function"]]
            c["sql_function"] = sql_function + " (binary collation)"
            c["sql"] = "SELECT %s(%s) AS x" % (
                sql_function,
                ",".join(map(literal, c["args"][1:])),
            )
        elif (
            options.upstream_aliases
            and c["function"]
            in ("starts_with_collator", "ends_with_collator", "replace_with_collator")
            and c["args"][0][0] == "STRING"
        ):
            sql_function = {
                "starts_with_collator": "starts_with",
                "ends_with_collator": "ends_with",
                "replace_with_collator": "replace",
            }[c["function"]]
            c["sql_function"] = sql_function + " (" + c["args"][0][1] + " collation)"
            c["sql"] = "SELECT %s(COLLATE(%s, %s), %s) AS x" % (
                sql_function,
                literal(c["args"][1]),
                literal(c["args"][0]),
                ",".join(map(literal, c["args"][2:])),
            )
        elif options.upstream_aliases and c["function"] == "regexp_match":
            typ = c["args"][1][0]
            pattern = "CONCAT(%s,%s,%s)" % (
                literal((typ, r"\A(?:")),
                literal(c["args"][1]),
                literal((typ, r")\z")),
            )
            c["sql_function"] = "regexp_contains (full match)"
            c["sql"] = "SELECT REGEXP_CONTAINS(%s,%s) AS x" % (
                literal(c["args"][0]),
                pattern,
            )
        else:
            c["sql"] = "SELECT %s(%s) AS x" % (
                sql_function,
                ",".join(map(literal, c["args"])),
            )
        req = urllib.request.Request(
            env["BIGQUERY_ENDPOINT"] + "/bigquery/v2/projects/test/queries",
            data=json.dumps({"query": c["sql"], "useLegacySql": False}).encode(),
            headers={"Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(req, timeout=10) as resp:
                data = json.load(resp)
            typ = data["schema"]["fields"][0]["type"]
            got = data["rows"][0]["f"][0]["v"]
            t, want = c["expected"]
            c["actual"] = [typ, got]
            driver_bytes = (
                options.upstream_aliases
                and (
                    c["function"] in ("lpad_bytes", "rpad_bytes")
                    or (c["function"] == "repeat" and c["args"][0][0] == "BYTES")
                )
                and t == "STRING"
            )
            if driver_bytes:
                c["comparison"] = "C++ std::string result compared to SQL BYTES"
                equal = (
                    typ == "BYTES"
                    and got is not None
                    and base64.b64decode(got, validate=True) == want.encode("utf-8")
                )
            elif got is None or want is None:
                equal = got is None and want is None
            elif t == "FLOAT":
                equal = math.isclose(float(got), want, rel_tol=1e-6, abs_tol=1e-9)
            elif t == "INTEGER":
                equal = int(got) == want
            elif t == "BOOLEAN":
                equal = str(got).lower() == str(want).lower()
            elif t == "BYTES":
                equal = base64.b64decode(got) == want.encode()
            else:
                equal = got == want
            c["status"] = "pass" if (driver_bytes or typ == t) and equal else "mismatch"
        except urllib.error.HTTPError as e:
            c["status"] = "http_error"
            c["actual"] = [e.code, e.read().decode(errors="replace")]
        except Exception as e:
            c["status"] = "harness_error"
            c["actual"] = str(e)
        counts[c["status"]] += 1
options.output.write_text(
    json.dumps(
        {
            "counts": counts,
            "parse_failures": parse_failures,
            "upstream_aliases": options.upstream_aliases,
            "represented_files": sorted({c["file"] for c in cases}),
            "cases": cases,
        },
        indent=2,
    )
)
print(counts)
