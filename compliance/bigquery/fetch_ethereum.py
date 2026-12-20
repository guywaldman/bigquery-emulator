"""Fetch a small, reproducible sample of public Ethereum blocks."""

import csv
import datetime
import hashlib
import io
import json
import sys
import urllib.request
from pathlib import Path

import pyarrow.parquet as parquet

EXPECTED_SHA256 = "ef6a014a40f3a8f195f8b4fcacfca1a94214a951bbb6269f9713e873779ee5d5"
REVISION = "d933c7485c86068c8ef2281f4bbb2c2c43f4dc50"
BASE = "https://huggingface.co/datasets/vnegi10/Ethereum_blockchain_parquet"
TREE = f"https://huggingface.co/api/datasets/vnegi10/Ethereum_blockchain_parquet/tree/{REVISION}/blocks?recursive=false&expand=false&limit=80"


def main():
    output = Path(sys.argv[1]) / "ethereum-blocks.csv"
    if output.exists() and hashlib.sha256(output.read_bytes()).hexdigest() == EXPECTED_SHA256:
        print(output)
        return
    with urllib.request.urlopen(TREE, timeout=30) as response:
        items = json.load(response)
    if len(items) != 80 or sum(item["size"] for item in items) >= 25_000_000:
        raise ValueError("Unexpected public dataset listing")
    days = {}
    for item in items:
        with urllib.request.urlopen(f"{BASE}/resolve/{REVISION}/{item['path']}", timeout=30) as response:
            data = response.read(item["size"] + 1)
        if len(data) != item["size"] or hashlib.sha256(data).hexdigest() != item["lfs"]["oid"]:
            raise ValueError(f"Unexpected file contents: {item['path']}")
        columns = parquet.read_table(io.BytesIO(data), columns=["block_number", "timestamp"]).to_pydict()
        for number, timestamp in zip(columns["block_number"], columns["timestamp"]):
            instant = datetime.datetime.fromtimestamp(timestamp, datetime.timezone.utc)
            day = instant.date()
            if day not in days or number < days[day][0]:
                days[day] = (number, instant.isoformat())
    content = io.StringIO(newline="")
    writer = csv.writer(content)
    writer.writerow(["block_number", "block_timestamp"])
    writer.writerows(days[day] for day in sorted(days))
    data = content.getvalue().encode()
    if hashlib.sha256(data).hexdigest() != EXPECTED_SHA256:
        raise ValueError("Unexpected fixture checksum")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(data)
    print(output)


if __name__ == "__main__":
    main()
