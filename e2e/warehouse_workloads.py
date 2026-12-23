import datetime
import os
from pathlib import Path

from google.api_core.exceptions import BadRequest
from google.cloud import bigquery


def run(client, dataset):
    def q(sql, config=None):
        return client.query(sql, job_config=config).result()

    def rows(sql, config=None):
        return [tuple(row.values()) for row in q(sql, config)]

    def table(name):
        return f'`{dataset}.wh_{name}`'

    def view_chain():
        t, v, w = map(table, ('base', 'daily', 'ranked'))
        q(f"""CREATE TABLE {t} PARTITION BY day CLUSTER BY team AS
            SELECT DATE '2024-01-01' day, 'a' team, 10 n UNION ALL
            SELECT DATE '2024-01-02', 'a', 20 UNION ALL
            SELECT DATE '2024-01-02', 'b', 5""")
        q(f'CREATE VIEW {v} AS SELECT team, day, SUM(n) n FROM {t} GROUP BY team, day')
        q(f"""CREATE VIEW {w} AS
            SELECT team, day, SUM(n) OVER (PARTITION BY team ORDER BY day) running
            FROM {v}""")
        assert rows(f'SELECT team, day, running FROM {w} ORDER BY team, day') == [
            ('a', datetime.date(2024, 1, 1), 10),
            ('a', datetime.date(2024, 1, 2), 30),
            ('b', datetime.date(2024, 1, 2), 5),
        ]
        meta = client.get_table(f'{dataset}.wh_base')
        assert meta.time_partitioning.field == 'day' and meta.clustering_fields == ['team']

    def range_partition():
        t = table('ranges')
        q(f'''CREATE TABLE {t} (id INT64, value STRING)
            PARTITION BY RANGE_BUCKET(id, GENERATE_ARRAY(0, 100, 10))
            CLUSTER BY value''')
        q(f"INSERT INTO {t} VALUES (NULL, 'n'), (-1, 'low'), (0, 'a'), "
          "(9, 'b'), (10, 'c'), (99, 'd'), (100, 'high')")
        assert rows(f'''SELECT IF(id IS NULL, 'null', IF(id < 0 OR id >= 100, 'outside', 'inside')) category,
                COUNT(*) n, SUM(COALESCE(id, 0)) total FROM {t}
            GROUP BY category ORDER BY category''') == [
                ('inside', 4, 118), ('null', 1, 0), ('outside', 2, 99)]
        meta = client.get_table(f'{dataset}.wh_ranges')
        assert meta.range_partitioning.field == 'id'
        assert (meta.range_partitioning.range_.start, meta.range_partitioning.range_.end,
                meta.range_partitioning.range_.interval) == (0, 100, 10)
        assert meta.clustering_fields == ['value']

    def shards():
        for year, data in [
            (2023, "SELECT 1 id, 5 amount UNION ALL SELECT 2, 6"),
            (2024, "SELECT 1 id, 9 amount UNION ALL SELECT 3, 7"),
        ]:
            q(f'CREATE TABLE {table("shard_" + str(year))} AS {data}')
        q(f'''CREATE TABLE {table('latest')} AS
            SELECT id, amount, _TABLE_SUFFIX year FROM `{dataset}.wh_shard_*`
            QUALIFY ROW_NUMBER() OVER (PARTITION BY id ORDER BY _TABLE_SUFFIX DESC) = 1''')
        assert rows(f'SELECT id, amount, year FROM {table("latest")} ORDER BY id') == [(1, 9, '2024'), (2, 6, '2023'), (3, 7, '2024')]
        assert [(f.name, f.field_type) for f in client.get_table(f'{dataset}.wh_latest').schema] == [('id', 'INTEGER'), ('amount', 'INTEGER'), ('year', 'STRING')]

    def failed_replace():
        t, v = table('safe_replace'), table('safe_view')
        q(f'''CREATE TABLE {t} PARTITION BY day CLUSTER BY id AS
            SELECT DATE '2024-01-01' day, 1 id, STRUCT(2 AS x, 3 AS y) info''')
        q(f'CREATE VIEW {v} AS SELECT id, info.x, info.y FROM {t}')
        try:
            q(f'CREATE OR REPLACE TABLE {t} AS SELECT missing FROM {t}')
        except BadRequest:
            pass
        else:
            raise AssertionError('invalid replacement succeeded')
        assert rows(f'SELECT * FROM {v}') == [(1, 2, 3)]
        meta = client.get_table(f'{dataset}.wh_safe_replace')
        assert [(f.name, f.field_type) for f in meta.schema] == [
            ('day', 'DATE'), ('id', 'INTEGER'), ('info', 'RECORD')]
        assert meta.time_partitioning.field == 'day' and meta.clustering_fields == ['id']

    def replace_view():
        t, v, w = table('view_source'), table('changing_view'), table('dependent_view')
        q(f'CREATE TABLE {t} AS SELECT 1 id, 10 n UNION ALL SELECT 2, 20')
        q(f'CREATE VIEW {v} AS SELECT id, n AS value FROM {t} WHERE id = 1')
        q(f'CREATE VIEW {w} AS SELECT SUM(value) total FROM {v}')
        assert rows(f'SELECT * FROM {w}') == [(10,)]
        q(f'CREATE OR REPLACE VIEW {v} AS SELECT id, n * 2 AS value FROM {t} WHERE id >= 2')
        q(f'INSERT INTO {t} VALUES (3, 30)')
        assert rows(f'SELECT * FROM {w}') == [(100,)]
        assert [(f.name, f.field_type) for f in client.get_table(f'{dataset}.wh_changing_view').schema] == [('id', 'INTEGER'), ('value', 'INTEGER')]

    def parameters_ctas():
        t = table('parameterized')
        config = bigquery.QueryJobConfig(query_parameters=[
            bigquery.ArrayQueryParameter('ids', 'INT64', [1, 2, 3, 4]),
            bigquery.ScalarQueryParameter('minimum', 'INT64', 2),
            bigquery.ScalarQueryParameter('factor', 'INT64', 10)])
        q(f'''CREATE TABLE {t} AS
            WITH filtered AS (SELECT id, id * @factor amount FROM UNNEST(@ids) id
                              WHERE id >= @minimum)
            SELECT id, amount, SUM(amount) OVER (ORDER BY id) running FROM filtered''', config)
        assert rows(f'SELECT id, amount, running FROM {t} ORDER BY id') == [
            (2, 20, 20), (3, 30, 50), (4, 40, 90)]
        assert [f.field_type for f in client.get_table(f'{dataset}.wh_parameterized').schema] == ['INTEGER', 'INTEGER', 'INTEGER']

    def schema_evolution():
        t = table('evolving')
        q(f'CREATE TABLE {t} (id INT64, info STRUCT<x INT64, y STRING>)')
        q(f"INSERT INTO {t} VALUES (1, STRUCT(10, 'a'))")
        q(f'ALTER TABLE {t} ADD COLUMN extra INT64')
        q(f'UPDATE {t} SET extra = info.x + id WHERE TRUE')
        q(f'ALTER TABLE {t} RENAME COLUMN extra TO score')
        assert rows(f'SELECT id, info.x, info.y, score FROM {t}') == [(1, 10, 'a', 11)]
        assert [f.name for f in client.get_table(f'{dataset}.wh_evolving').schema] == ['id', 'info', 'score']

    def udf_ctas():
        t = table('udf_result')
        q(f'''CREATE TEMP FUNCTION bump(x INT64) AS (x + 3);
            CREATE TABLE {t} AS SELECT x id, bump(x) value FROM UNNEST([1,2,3]) x''')
        assert rows(f'SELECT id, value FROM {t} ORDER BY id') == [(1, 4), (2, 5), (3, 6)]
        assert [f.field_type for f in client.get_table(f'{dataset}.wh_udf_result').schema] == ['INTEGER', 'INTEGER']

    def truncate_insert():
        t = table('truncate')
        q(f'CREATE TABLE {t} (id INT64, value STRING)')
        q(f"INSERT INTO {t} VALUES (1, 'old'), (2, 'old')")
        export_name = dataset.split('.')[1]
        q(f'''EXPORT DATA OPTIONS(uri='gs://wh-export/{export_name}-*.parquet',
                format='PARQUET', compression='SNAPPY') AS
            SELECT id, value FROM {t} ORDER BY id''')
        q(f'TRUNCATE TABLE {t}')
        path = Path(os.environ.get('EXPORT_DIR', 'exports')) / 'wh-export' / f"{export_name}-000000000000.parquet"
        config = bigquery.LoadJobConfig(source_format=bigquery.SourceFormat.PARQUET)
        with path.open('rb') as exported:
            client.load_table_from_file(exported, f'{dataset}.wh_truncate', job_config=config).result()
        assert rows(f'SELECT * FROM {t} ORDER BY id') == [(1, 'old'), (2, 'old')]
        assert [(f.name, f.field_type) for f in client.get_table(f'{dataset}.wh_truncate').schema] == [('id', 'INTEGER'), ('value', 'STRING')]

    def alter_options():
        t = table('options')
        q(f"""CREATE TABLE {t} (id INT64, day DATE, label STRING)
            PARTITION BY day CLUSTER BY id OPTIONS(description='before')""")
        assert client.get_table(f'{dataset}.wh_options').description == 'before'
        q(f"INSERT INTO {t} VALUES (1, DATE '2024-01-01', 'a')")
        q(f"ALTER TABLE {t} SET OPTIONS(description='after')")
        try:
            q(f"ALTER TABLE {t} SET OPTIONS(description=123)")
        except BadRequest:
            pass
        else:
            raise AssertionError('invalid description accepted')
        meta = client.get_table(f'{dataset}.wh_options')
        assert meta.description == 'after'
        assert meta.time_partitioning.field == 'day' and meta.clustering_fields == ['id']
        assert rows(f'SELECT id, label FROM {t}') == [(1, 'a')]
        ctas = table('options_ctas')
        q(f"CREATE TABLE {ctas} OPTIONS(description='ctas') AS SELECT 42 AS n")
        assert client.get_table(f'{dataset}.wh_options_ctas').description == 'ctas'
        assert rows(f'SELECT n FROM {ctas}') == [(42,)]

    for case in (
        view_chain, range_partition, shards, failed_replace, replace_view,
        parameters_ctas, schema_evolution, udf_ctas, truncate_insert, alter_options,
    ):
        case()
