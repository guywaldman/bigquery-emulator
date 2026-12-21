import datetime
import decimal

from google.cloud import bigquery


def run(client, dataset):
    cases = [
        ("json_items", """
          WITH orders AS (
            SELECT 1 id, JSON '{"items":[{"sku":"a","qty":2},{"sku":"b","qty":3}]}' doc UNION ALL
            SELECT 2, JSON '{"items":[{"sku":"a","qty":4}]}'
          ), items AS (
            SELECT id, JSON_VALUE(item, '$.sku') sku, CAST(JSON_VALUE(item, '$.qty') AS INT64) qty
            FROM orders, UNNEST(JSON_QUERY_ARRAY(doc, '$.items')) item
          )
          SELECT sku, SUM(qty) units, COUNT(DISTINCT id) orders FROM items GROUP BY sku ORDER BY sku
        """, [("a", 6, 2), ("b", 3, 1)], ["STRING", "INTEGER", "INTEGER"], None),
        ("top_sales", """
          WITH sales AS (
            SELECT IF(MOD(x, 2)=0, 'east', 'west') region,
                   IF(MOD(x, 4)<2, 'a', 'b') product, x amount
            FROM UNNEST(GENERATE_ARRAY(1, 100)) x
          ), totals AS (
            SELECT region, product, SUM(amount) amount, COUNT(DISTINCT amount) n
            FROM sales GROUP BY region, product HAVING COUNT(*) >= 20
          ), ranked AS (
            SELECT *, ROW_NUMBER() OVER (PARTITION BY region ORDER BY amount DESC) position,
              SUM(amount) OVER (PARTITION BY region) region_total FROM totals
          )
          SELECT region, product, amount, n, region_total FROM ranked WHERE position = 1 ORDER BY region
        """, [("east", "a", 1300, 25, 2550), ("west", "b", 1275, 25, 2500)],
         ["STRING", "STRING", "INTEGER", "INTEGER", "INTEGER"], None),
        ("pivot_totals", """
          WITH sales AS (SELECT 'a' product, 'q1' period, 10 amount UNION ALL SELECT 'a','q2',15
                         UNION ALL SELECT 'b','q1',4 UNION ALL SELECT 'b','q2',6),
          p AS (SELECT * FROM sales PIVOT(SUM(amount) FOR period IN ('q1', 'q2')))
          SELECT product, q1, q2, q1 + q2 total FROM p ORDER BY total DESC
        """, [("a", 10, 15, 25), ("b", 4, 6, 10)], ["STRING", "INTEGER", "INTEGER", "INTEGER"], None),
        ("numeric_group", """
          WITH ledger AS (
            SELECT 'a' account, BIGNUMERIC '9007199254740993.123456789012345678' amount UNION ALL
            SELECT 'a', BIGNUMERIC '-9007199254740992.023456789012345678' UNION ALL
            SELECT 'b', BIGNUMERIC '1.2' UNION ALL SELECT 'b', BIGNUMERIC '2.3'
          ), totals AS (SELECT account, SUM(amount) balance, COUNT(*) n FROM ledger GROUP BY account)
          SELECT account, balance, balance * BIGNUMERIC '2' doubled, n FROM totals ORDER BY account
        """, [("a", decimal.Decimal('1.1'), decimal.Decimal('2.2'), 2),
               ("b", decimal.Decimal('3.5'), decimal.Decimal('7'), 2)],
         ["STRING", "BIGNUMERIC", "BIGNUMERIC", "INTEGER"], None),
        ("calendar_window", """
          WITH days AS (SELECT d FROM UNNEST(GENERATE_DATE_ARRAY(DATE '2024-02-28', DATE '2024-03-02')) d),
          events AS (SELECT DATE '2024-02-28' d, 2 n UNION ALL SELECT DATE '2024-03-01', 5),
          daily AS (SELECT days.d, COALESCE(events.n, 0) n FROM days LEFT JOIN events USING (d))
          SELECT d, n, SUM(n) OVER (ORDER BY d ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) rolling
          FROM daily ORDER BY d
        """, [(datetime.date(2024,2,28),2,2), (datetime.date(2024,2,29),0,2),
               (datetime.date(2024,3,1),5,5), (datetime.date(2024,3,2),0,5)], ["DATE", "INTEGER", "INTEGER"], None),
        ("geographic_nearest", """
          WITH origins AS (SELECT 'dateline' region, ST_GEOGPOINT(179, 0) point UNION ALL
                           SELECT 'equator', ST_GEOGPOINT(0, 0)),
          places AS (SELECT 'west' name, ST_GEOGPOINT(-179, 0) point UNION ALL
                     SELECT 'east', ST_GEOGPOINT(1, 0)),
          distances AS (SELECT o.region, p.name, ST_DISTANCE(o.point, p.point) meters
                        FROM origins o CROSS JOIN places p),
          ranked AS (SELECT *, ROW_NUMBER() OVER(PARTITION BY region ORDER BY meters) rn FROM distances)
          SELECT region, name, CAST(ROUND(meters / 1000) AS INT64) km FROM ranked WHERE rn=1 ORDER BY region
        """, [("dateline", "west", 222), ("equator", "east", 111)], ["STRING", "STRING", "INTEGER"], None),
        ("recursive_paths", """
          WITH RECURSIVE edges AS (SELECT 1 src, 2 dst, 2 cost UNION ALL SELECT 1,3,1 UNION ALL
                                   SELECT 2,4,2 UNION ALL SELECT 3,4,5),
          paths AS (SELECT 1 node, 0 cost, 0 depth UNION ALL
                    SELECT e.dst, p.cost + e.cost, p.depth + 1 FROM paths p JOIN edges e ON p.node=e.src),
          ranked AS (SELECT *, ROW_NUMBER() OVER(PARTITION BY node ORDER BY cost, depth) rn FROM paths)
          SELECT node, cost, depth FROM ranked WHERE rn=1 ORDER BY node
        """, [(1,0,0), (2,2,1), (3,1,1), (4,4,2)], ["INTEGER", "INTEGER", "INTEGER"], None),
        ("parameter_filter", """
          WITH limits AS (SELECT p.kind, p.n FROM UNNEST(@limits) p),
          grid AS (SELECT kind, x FROM limits CROSS JOIN UNNEST(GENERATE_ARRAY(1, n)) x),
          facts AS (SELECT 'a' kind, 1 x, 7 amount UNION ALL SELECT 'a',2,3 UNION ALL
                    SELECT 'b',2,5 UNION ALL SELECT 'b',3,8),
          joined AS (SELECT g.kind, g.x, f.amount FROM grid g LEFT JOIN facts f
                     ON g.kind=f.kind AND g.x=f.x)
          SELECT kind, COUNT(*) cells, COUNT(amount) hits, SUM(COALESCE(amount,0)) total
          FROM joined GROUP BY kind ORDER BY kind
        """, [("a",2,2,10), ("b",3,2,13)], ["STRING", "INTEGER", "INTEGER", "INTEGER"],
         bigquery.QueryJobConfig(query_parameters=[bigquery.ArrayQueryParameter("limits", "STRUCT", [
             bigquery.StructQueryParameter(None, bigquery.ScalarQueryParameter("kind", "STRING", "a"),
                                           bigquery.ScalarQueryParameter("n", "INT64", 2)),
             bigquery.StructQueryParameter(None, bigquery.ScalarQueryParameter("kind", "STRING", "b"),
                                           bigquery.ScalarQueryParameter("n", "INT64", 3)),
         ])])),
        ("grouping_cube", """
          WITH sales AS (SELECT 'east' region, 'a' product, 2 amount UNION ALL
                         SELECT 'east', 'b', 3 UNION ALL SELECT 'west', 'a', 4)
          SELECT region, product, GROUPING(region) gr, GROUPING(product) gp, SUM(amount) total
          FROM sales GROUP BY CUBE(region, product) ORDER BY gr, gp, region, product
        """, [("east","a",0,0,2), ("east","b",0,0,3), ("west","a",0,0,4),
               ("east",None,0,1,5), ("west",None,0,1,4), (None,"a",1,0,6),
               (None,"b",1,0,3), (None,None,1,1,9)], ["STRING", "STRING", "INTEGER", "INTEGER", "INTEGER"], None),
        ("join_antijoin", """
          WITH customers AS (SELECT x id FROM UNNEST(GENERATE_ARRAY(1, 20)) x),
          orders AS (SELECT x customer_id, x amount FROM UNNEST(GENERATE_ARRAY(1, 20)) x WHERE MOD(x, 3)=0),
          totals AS (SELECT customer_id, SUM(amount) total FROM orders GROUP BY customer_id),
          missing AS (SELECT c.id FROM customers c LEFT JOIN totals t ON c.id=t.customer_id WHERE t.customer_id IS NULL)
          SELECT MOD(id,2) parity, COUNT(*) n, SUM(id) total FROM missing GROUP BY parity ORDER BY parity
        """, [(0, 7, 74), (1, 7, 73)], ["INTEGER", "INTEGER", "INTEGER"], None),
    ]
    for name, sql, expected, types, config in cases:
        try:
            result = client.query(sql, job_config=config).result()
        except Exception as error:
            error.add_note(name)
            raise
        actual = [tuple(row.values()) for row in result]
        assert actual == expected, (name, actual, expected)
        assert [field.field_type for field in result.schema] == types, (name, result.schema, types)
