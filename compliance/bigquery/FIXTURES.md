The optional public fixture loader requires `BQ_FIXTURE_DIR` and Python packages `pycountry` and `shapely`. Place these source files in that directory before entering the loopback sandbox.

- `shakespeare.csv` is the full 164,656-row public sample export from https://gist.githubusercontent.com/zross/ab72ba3250a3ee58e4e7/raw/shakespeare.csv, SHA-256 `a73c118f74e8e05686cfd917c4708486f199831f263df2b4c3750020d8a56aa2`. The loader ignores the CSV index and creates the upstream local copy using its SQL.
- `station_information.json` and `station_status.json` come from the Citi Bike GBFS discovery at https://gbfs.citibikenyc.com/gbfs/gbfs.json. The loader joins station IDs and exposes the four columns used by the tests. Feed contents change over time.
- `tracts.geojson` is the Delaware subset of 2015 Census tract geometries at https://raw.githubusercontent.com/arcee123/GIS_GEOJSON_CENSUS_TRACTS/be37b84671cdedc632ae732fd3a01d9a9f970659/10.geojson. Only `tract_geom` is loaded.
- ISO country records come from `pycountry`. The local table contains names and alpha-2/alpha-3 codes, a subset of the public table schema.

Fixtures are populated through ordinary BigQuery API calls. They are public-data subsets, not replicas of the live tables.
- `hn/*.parquet` contains monthly Hacker News records from October 2006 through January 2008 from the pinned https://huggingface.co/datasets/open-index/hacker-news/tree/c54ced5973b95d80cd934b8921f44ec8d87c3cd1/data dataset. The loader exposes `id`, `by`, `timestamp`, and `dead` only, for 107,212 source rows.

Fetch the inputs before entering the sandbox with `python compliance/bigquery/fetch_fixtures.py /path/to/fixtures`. Install `pycountry`, `shapely`, and `pyarrow` in the test environment.

- `ssa-DE.csv` is the 29,958 Delaware SSA state-name records from 1910 through 2013 from the pinned [public mirror](https://huggingface.co/datasets/snad-space/us-names-by-state/tree/e60f3ca36aa4108a04b5317d4161c01be622c452). The source is the SSA state baby-name dataset.
- `ncbirths.csv` is the 1,000-record North Carolina birth sample from [OpenIntro](https://www.openintro.org/data/index.php?data=ncbirths). It substitutes for `samples.natality`; the source does not provide years, so both year fields are NULL.
- `gsod.csv` is one station's 2004 [NOAA GSOD daily records](https://www.ncei.noaa.gov/data/global-summary-of-the-day/access/2004/72306013722.csv), a subset substitute for `samples.gsod`.
- `cloud-samples-data/bigquery/federated-formats-reference-file-schema/` contains the public Avro and Parquet samples from the matching Google Cloud Storage bucket. The runner copies these files into its temporary local export directory before starting tests.
- `births14.csv` is a 1,000-record [2014 U.S. birth sample](https://www.openintro.org/data/index.php?data=births14). The source has no state field; that value is NULL. `gsod2014.csv` contains [2014 NOAA GSOD records](https://www.ncei.noaa.gov/data/global-summary-of-the-day/access/2014/72306013722.csv) for the same weather station.
- `stackoverflow-questions.json` is a [public Stack Exchange API sample](https://api.stackexchange.com/docs/questions) of up to 100 Stack Overflow questions tagged `google-bigquery`. It supplies question ID, view count and tags as a subset of `stackoverflow.posts_questions`; contents change over time.

For the partition-listing test, `python compliance/bigquery/fetch_ethereum.py /path/to/fixtures` downloads under 25 MB from the public [Ethereum blockchain parquet dataset](https://huggingface.co/datasets/vnegi10/Ethereum_blockchain_parquet) at revision `d933c7485c86068c8ef2281f4bbb2c2c43f4dc50` (GPL-3.0). It verifies the source hashes and keeps the lowest numbered sampled block for each observed UTC day. The resulting optional CSV is loaded as a day-partitioned table through the BigQuery API. It is a sample, not the complete public table.

- `biglake-public-nyc-taxi-iceberg.public_data.nyc_taxicab` is a metadata-only subset of the [documented public Iceberg catalog](https://docs.cloud.google.com/lakehouse/docs/public-datasets). It exposes the documented `passenger_count` and `trip_distance` fields and contains no rows.

- `cloud-samples-data/bigquery/udfs/max-value.js` is Google's public JavaScript UDF sample. The fetcher verifies SHA-256 `cb3b51c2a0325e5f024e15153553cd03d4e34dc671bc7f6edb08c2a2a45133f3`.
