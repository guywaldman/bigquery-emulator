"""Fetch public fixture inputs before entering the loopback-only sandbox."""

import argparse
import hashlib
import gzip
import tempfile
import json
from pathlib import Path
from urllib.request import Request, urlopen


def open_url(url):
    return urlopen(
        Request(url, headers={"User-Agent": "bigquery-emulator fixture fetcher", "Accept": "*/*"}),
        timeout=60,
    )


def fetch(url, path, sha256=None):
    path.parent.mkdir(parents=True, exist_ok=True)

    def valid(file):
        return sha256 is None or hashlib.sha256(file.read_bytes()).hexdigest() == sha256

    if path.exists() and valid(path):
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as output:
        temporary = Path(output.name)
        try:
            with open_url(url) as response:
                source = gzip.GzipFile(fileobj=response) if response.headers.get("Content-Encoding") == "gzip" else response
                while chunk := source.read(1024 * 1024):
                    output.write(chunk)
        except BaseException:
            temporary.unlink(missing_ok=True)
            raise
    try:
        if not valid(temporary):
            raise ValueError(f"Checksum mismatch for {path.name}")
        temporary.replace(path)
    finally:
        temporary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--storage", action="store_true")
    args = parser.parse_args()
    target = args.directory
    fetch(
        "https://gist.githubusercontent.com/zross/ab72ba3250a3ee58e4e7/raw/shakespeare.csv",
        target / "shakespeare.csv",
        "a73c118f74e8e05686cfd917c4708486f199831f263df2b4c3750020d8a56aa2",
    )
    fetch(
        "https://raw.githubusercontent.com/arcee123/GIS_GEOJSON_CENSUS_TRACTS/be37b84671cdedc632ae732fd3a01d9a9f970659/10.geojson",
        target / "tracts.geojson",
    )
    stations = ("station_information", "station_status")
    if any(not (target / f"{name}.json").exists() for name in stations):
        with open_url("https://gbfs.citibikenyc.com/gbfs/gbfs.json") as response:
            feeds = json.load(response)["data"]["en"]["feeds"]
        for name in stations:
            url = next(feed["url"] for feed in feeds if feed["name"] == name)
            fetch(url, target / f"{name}.json")
    fetch(
        "https://huggingface.co/datasets/snad-space/us-names-by-state/resolve/e60f3ca36aa4108a04b5317d4161c01be622c452/DE.csv",
        target / "ssa-DE.csv",
    )
    if args.storage:
        return
    fetch("https://www.openintro.org/data/csv/ncbirths.csv", target / "ncbirths.csv")
    fetch("https://www.openintro.org/data/csv/births14.csv", target / "births14.csv")
    fetch(
        "https://api.stackexchange.com/2.3/questions?order=desc&sort=votes&tagged=google-bigquery&site=stackoverflow&pagesize=100",
        target / "stackoverflow-questions.json",
    )
    fetch(
        "https://www.ncei.noaa.gov/data/global-summary-of-the-day/access/2004/72306013722.csv",
        target / "gsod.csv",
    )
    fetch(
        "https://www.ncei.noaa.gov/data/global-summary-of-the-day/access/2014/72306013722.csv",
        target / "gsod2014.csv",
    )
    fetch(
        "https://storage.googleapis.com/cloud-samples-data/bigquery/udfs/max-value.js",
        target / "cloud-samples-data/bigquery/udfs/max-value.js",
        "cb3b51c2a0325e5f024e15153553cd03d4e34dc671bc7f6edb08c2a2a45133f3",
    )
    sample_url = "https://storage.googleapis.com/cloud-samples-data/bigquery/federated-formats-reference-file-schema"
    for extension in ("avro", "parquet"):
        for prefix in ("a", "b", "c"):
            name = f"{prefix}-twitter.{extension}"
            fetch(
                f"{sample_url}/{name}",
                target
                / "cloud-samples-data/bigquery/federated-formats-reference-file-schema"
                / name,
            )
    base = "https://huggingface.co/datasets/open-index/hacker-news/resolve/c54ced5973b95d80cd934b8921f44ec8d87c3cd1/data"
    for year, months in (
        (2006, range(10, 13)),
        (2007, range(1, 13)),
        (2008, range(1, 2)),
    ):
        for month in months:
            name = f"{year}-{month:02}.parquet"
            fetch(f"{base}/{year}/{name}", target / "hn" / name)


if __name__ == "__main__":
    main()
