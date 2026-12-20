import re


def fixture_name(sql):
    match = re.match(
        r"\s*CREATE\s+(?:OR\s+REPLACE\s+)?(?:TEMP(?:ORARY)?\s+)?(?:AGGREGATE\s+)?(?:PROPERTY\s+GRAPH|TABLE\s+FUNCTION|TABLE|VIEW|FUNCTION|CONSTANT)\s+(?:IF\s+NOT\s+EXISTS\s+)?(`[^`]+`|[\w.]+)",
        sql,
        re.I,
    )
    return match.group(1).strip("`").split(".")[-1] if match else None


def depends_on_failed_fixture(sql, fixtures):
    failed = [
        f
        for f in fixtures
        if f.get("failed")
        or f["status"] == "skip"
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
