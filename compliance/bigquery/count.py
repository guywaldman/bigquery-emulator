"""Count unique pytest test IDs, including overlapping teardown errors."""

import collections
import sys
import xml.etree.ElementTree as ET

cases = collections.defaultdict(set)
for case in ET.parse(sys.argv[1]).iter("testcase"):
    outcome = {
        child.tag for child in case if child.tag in ("failure", "error", "skipped")
    }
    cases[(case.get("classname"), case.get("name"))].update(outcome)
counts = collections.Counter(
    next(
        (kind for kind in ("failure", "error", "skipped") if kind in outcomes), "passed"
    )
    for outcomes in cases.values()
)
print(
    f"collected={len(cases)} passed={counts['passed']} failed={counts['failure']} errors={counts['error']} skipped={counts['skipped']}"
)
print(
    f"overlapping failure and error={sum('failure' in v and 'error' in v for v in cases.values())}"
)
