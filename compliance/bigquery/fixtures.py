"""Load documented public datasets into an isolated emulator using BigQuery APIs."""

import csv
import hashlib
import json
import os
from pathlib import Path


def seed(rest_endpoint, storage=False):
    from google.auth.credentials import AnonymousCredentials
    from google.cloud import bigquery
    import pycountry
    from shapely.geometry import shape

    source = Path(os.environ["BQ_FIXTURE_DIR"])
    client = bigquery.Client(
        project="local-test-project",
        credentials=AnonymousCredentials(),
        client_options={"api_endpoint": rest_endpoint},
    )

    def dataset(project, name):
        client.create_dataset(bigquery.Dataset(f"{project}.{name}"), exists_ok=True)

    def table(project, dataset_name, name, schema, rows, partition_field=None):
        dataset(project, dataset_name)
        target = bigquery.Table(
            f"{project}.{dataset_name}.{name}",
            schema=[bigquery.SchemaField(*field) for field in schema],
        )
        if partition_field:
            target.time_partitioning = bigquery.TimePartitioning(field=partition_field)
        client.create_table(target, exists_ok=True)
        batch = []
        for row in rows:
            batch.append(row)
            if len(batch) == 1000:
                errors = client.insert_rows_json(target, batch)
                if errors:
                    raise RuntimeError(f"Fixture insert failed: {errors}")
                batch.clear()
        if batch:
            errors = client.insert_rows_json(target, batch)
            if errors:
                raise RuntimeError(f"Fixture insert failed: {errors}")

    if not storage:
        # Metadata-only subset of Google's documented public Iceberg catalog.
        catalog = bigquery.Dataset(bigquery.DatasetReference(
            "bigquery-public-data", "biglake-public-nyc-taxi-iceberg.public_data"
        ))
        catalog._properties["externalCatalogDatasetOptions"] = {
            "defaultStorageLocationUri": "gs://biglake-public-nyc-taxi-iceberg"
        }
        client.create_dataset(catalog, exists_ok=True)
        taxi = bigquery.Table(
            catalog.reference.table("nyc_taxicab"),
            schema=[bigquery.SchemaField("passenger_count", "INTEGER"),
                    bigquery.SchemaField("trip_distance", "FLOAT")],
        )
        client.create_table(taxi, exists_ok=True)

        blocks = source / "ethereum-blocks.csv"
        if blocks.exists():
            if hashlib.sha256(blocks.read_bytes()).hexdigest() != "ef6a014a40f3a8f195f8b4fcacfca1a94214a951bbb6269f9713e873779ee5d5":
                raise ValueError("Unexpected Ethereum fixture checksum")
            with blocks.open(newline="") as f:
                table(
                    "bigquery-public-data", "ethereum_blockchain", "blocks",
                    [("block_number", "INTEGER"), ("block_timestamp", "TIMESTAMP")],
                    ({"block_number": int(r["block_number"]), "block_timestamp": r["block_timestamp"]} for r in csv.DictReader(f)),
                    partition_field="block_timestamp",
                )

    shakespeare = source / "shakespeare.csv"
    if (
        hashlib.sha256(shakespeare.read_bytes()).hexdigest()
        != "a73c118f74e8e05686cfd917c4708486f199831f263df2b4c3750020d8a56aa2"
    ):
        raise ValueError("Unexpected Shakespeare fixture checksum")
    with shakespeare.open(newline="") as f:
        rows = (
            {
                "word": r["word"],
                "word_count": int(r["word_count"]),
                "corpus": r["corpus"],
                "corpus_date": int(r["corpus_date"]),
            }
            for r in csv.DictReader(f)
        )
        table(
            "bigquery-public-data",
            "samples",
            "shakespeare",
            [
                ("word", "STRING"),
                ("word_count", "INTEGER"),
                ("corpus", "STRING"),
                ("corpus_date", "INTEGER"),
            ],
            rows,
        )

    if not storage:
        def birth_rows():
            for filename, year, state, sex_field in (
                ("ncbirths.csv", None, "NC", "gender"),
                ("births14.csv", 2014, None, "sex"),
            ):
                path = source / filename
                if not path.exists():
                    continue
                with path.open(newline="") as f:
                    for row in csv.DictReader(f):
                        sex = row[sex_field]
                        yield {
                            "state": state,
                            "gender": sex if sex in ("male", "female") else None,
                            "is_male": sex == "male" if sex in ("male", "female") else None,
                            "year": year,
                            "source_year": year,
                        }

        if (source / "ncbirths.csv").exists() or (source / "births14.csv").exists():
            table(
                "bigquery-public-data",
                "samples",
                "natality",
                [
                    ("state", "STRING"),
                    ("gender", "STRING"),
                    ("is_male", "BOOLEAN"),
                    ("year", "INTEGER"),
                    ("source_year", "INTEGER"),
                ],
                birth_rows(),
            )

        def weather_rows():
            for filename in ("gsod.csv", "gsod2014.csv"):
                path = source / filename
                if not path.exists():
                    continue
                with path.open(newline="") as f:
                    for row in csv.DictReader(f):
                        yield {
                            "year": int(row["DATE"][:4]),
                            "wban_number": int(row["STATION"][-5:]),
                        }

        if (source / "gsod.csv").exists() or (source / "gsod2014.csv").exists():
            table(
                "bigquery-public-data",
                "samples",
                "gsod",
                [("year", "INTEGER"), ("wban_number", "INTEGER")],
                weather_rows(),
            )
        questions = source / "stackoverflow-questions.json"
        if questions.exists():
            with questions.open() as f:
                items = json.load(f)["items"]
            table(
                "bigquery-public-data",
                "stackoverflow",
                "posts_questions",
                [("id", "INTEGER"), ("view_count", "INTEGER"), ("tags", "STRING")],
                (
                    {
                        "id": item["question_id"],
                        "view_count": item["view_count"],
                        "tags": "|".join(item["tags"]),
                    }
                    for item in items
                ),
            )
    dataset("local-test-project", "public_samples_copy")
    client.query(
        "CREATE TABLE public_samples_copy.shakespeare AS SELECT * FROM `bigquery-public-data.samples.shakespeare`"
    ).result()
    countries = (
        {"country_name": c.name, "alpha_2_code": c.alpha_2, "alpha_3_code": c.alpha_3}
        for c in pycountry.countries
    )
    table(
        "bigquery-public-data",
        "utility_us",
        "country_code_iso",
        [
            ("country_name", "STRING"),
            ("alpha_2_code", "STRING"),
            ("alpha_3_code", "STRING"),
        ],
        countries,
    )
    info = json.loads((source / "station_information.json").read_text())["data"][
        "stations"
    ]
    statuses = {
        r["station_id"]: r
        for r in json.loads((source / "station_status.json").read_text())["data"][
            "stations"
        ]
    }
    stations = (
        {
            "name": r["name"],
            "latitude": r["lat"],
            "longitude": r["lon"],
            "num_bikes_available": statuses[r["station_id"]]["num_bikes_available"],
        }
        for r in info
        if r["station_id"] in statuses
    )
    table(
        "bigquery-public-data",
        "new_york_citibike",
        "citibike_stations",
        [
            ("name", "STRING"),
            ("latitude", "FLOAT"),
            ("longitude", "FLOAT"),
            ("num_bikes_available", "INTEGER"),
        ],
        stations,
    )
    tracts = json.loads((source / "tracts.geojson").read_text())["features"]
    table(
        "bigquery-public-data",
        "geo_census_tracts",
        "us_census_tracts_national",
        [("tract_geom", "STRING")],
        ({"tract_geom": shape(r["geometry"]).wkt} for r in tracts),
    )

    if not storage:
        import pyarrow.parquet as parquet

        hn_files = sorted((source / "hn").glob("*.parquet"))
        if (
            not hn_files
            or hn_files[0].stem != "2006-10"
            or not any(p.stem == "2008-01" for p in hn_files)
        ):
            raise ValueError("Missing Hacker News monthly fixture files")

        def hacker_news_rows():
            for path in hn_files:
                if path.stem > "2008-01":
                    break
                for batch in parquet.ParquetFile(path).iter_batches(
                    columns=["id", "by", "time", "dead"]
                ):
                    for row in batch.to_pylist():
                        yield {
                            "id": row["id"],
                            "by": row["by"],
                            "timestamp": row["time"].isoformat(),
                            "dead": bool(row["dead"]),
                        }

        table(
            "bigquery-public-data",
            "hacker_news",
            "full",
            [
                ("id", "INTEGER"),
                ("by", "STRING"),
                ("timestamp", "TIMESTAMP"),
                ("dead", "BOOLEAN"),
            ],
            hacker_news_rows(),
        )

    with (source / "ssa-DE.csv").open(newline="") as f:
        names = (
            {
                "state": r["State"],
                "gender": r["Gender"],
                "year": int(r["Year"]),
                "name": r["Name"],
                "number": int(r["Count"]),
            }
            for r in csv.DictReader(f)
            if 1910 <= int(r["Year"]) <= 2013
        )
        table(
            "bigquery-public-data",
            "usa_names",
            "usa_1910_2013",
            [
                ("state", "STRING"),
                ("gender", "STRING"),
                ("year", "INTEGER"),
                ("name", "STRING"),
                ("number", "INTEGER"),
            ],
            names,
        )
