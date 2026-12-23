import datetime
import decimal


def run(client, dataset):
    table = f"{dataset}.sc_inventory"
    client.query(f"CREATE TABLE `{table}` (id INT64, v INT64)").result()
    cases = [
        ("merge_replay", """
            CREATE TEMP TABLE ledger AS SELECT 1 id,10 amount UNION ALL SELECT 2,20;
            CREATE TEMP TABLE changes AS SELECT 1 id,5 delta,1 seq UNION ALL
              SELECT 1,7,2 UNION ALL SELECT 3,30,1;
            MERGE ledger t USING (SELECT id,delta FROM changes
              QUALIFY ROW_NUMBER() OVER(PARTITION BY id ORDER BY seq DESC)=1) s
              ON t.id=s.id WHEN MATCHED THEN UPDATE SET amount=t.amount+s.delta
              WHEN NOT MATCHED THEN INSERT(id,amount) VALUES(s.id,s.delta);
            SELECT id,amount,SUM(amount) OVER(ORDER BY id) running FROM ledger ORDER BY id;
        """, [(1,17,17),(2,20,37),(3,30,67)], [("id","INTEGER"),("amount","INTEGER"),("running","INTEGER")]),
        ("dynamic_loop", """
            DECLARE i INT64 DEFAULT 0; DECLARE total INT64 DEFAULT 0; DECLARE next INT64;
            CREATE TEMP TABLE audit AS SELECT 0 step,0 square;
            WHILE i<4 DO SET i=i+1;
              EXECUTE IMMEDIATE 'SELECT @v * @v' INTO next USING i AS v;
              SET total=total+next; INSERT INTO audit SELECT i,next;
            END WHILE;
            SELECT i AS i,total AS total,SUM(square) AS checked,COUNT(*) AS n FROM audit;
        """, [(4,30,30,5)], [("i","INTEGER"),("total","INTEGER"),("checked","INTEGER"),("n","INTEGER")]),
        ("typed_udf_json", """
            CREATE TEMP FUNCTION qty(x INT64, factor INT64) AS (x*factor);
            WITH source AS (SELECT JSON '{"items":[{"v":2},{"v":3}]}' j)
            SELECT SUM(qty(LAX_INT64(JSON_QUERY(v,'$.v')),2)) total, COUNT(*) n
            FROM source, UNNEST(JSON_QUERY_ARRAY(j,'$.items')) v;
        """, [(10,2)], [("total","INTEGER"),("n","INTEGER")]),
        ("rollback_handler", """
            DECLARE recovered BOOL DEFAULT FALSE;
            CREATE TEMP TABLE inventory AS SELECT 1 id,10 qty UNION ALL SELECT 2,20;
            BEGIN
              BEGIN TRANSACTION; UPDATE inventory SET qty=qty+5 WHERE TRUE;
              INSERT INTO inventory VALUES(3,30); SELECT ERROR('rollback');
            EXCEPTION WHEN ERROR THEN ROLLBACK TRANSACTION; SET recovered=TRUE; END;
            SELECT recovered AS recovered,SUM(qty) total,COUNT(*) n FROM inventory;
        """, [(True,30,2)], [("recovered","BOOLEAN"),("total","INTEGER"),("n","INTEGER")]),
        ("month_end", """
            DECLARE d DATE DEFAULT DATE '2024-01-31'; DECLARE i INT64 DEFAULT 0;
            WHILE i<2 DO SET d=DATE_ADD(d,INTERVAL 1 MONTH); SET i=i+1; END WHILE;
            SELECT d AS d,i AS i,DATE_DIFF(d,DATE '2024-01-31',DAY) days;
        """, [(datetime.date(2024,3,29),2,58)], [("d","DATE"),("i","INTEGER"),("days","INTEGER")]),
        ("scope", """
            DECLARE x INT64 DEFAULT 4; DECLARE outv INT64 DEFAULT 0;
            BEGIN DECLARE y INT64 DEFAULT 3;
              SET outv=(WITH vals AS (SELECT v FROM UNNEST([1,2,3]) v)
                SELECT SUM(v*y) FROM vals);
            END;
            SELECT x AS x,outv AS outv,STRUCT(x AS x,outv AS outv) pair,
              (SELECT COUNTIF(v>x) FROM UNNEST([2,4,6]) v) AS above;
        """, [(4,18,{"x":4,"outv":18},1)], [("x","INTEGER"),("outv","INTEGER"),("pair","RECORD"),("above","INTEGER")]),
        ("numeric_audit", """
            DECLARE i INT64 DEFAULT 0;
            CREATE TEMP TABLE balances AS SELECT 1 id,NUMERIC '1.00' amount;
            CREATE TEMP TABLE audit AS SELECT 0 step,NUMERIC '1.00' amount;
            WHILE i<3 DO UPDATE balances SET amount=amount+NUMERIC '0.25' WHERE TRUE; SET i=i+1;
              INSERT INTO audit SELECT i,amount FROM balances;
            END WHILE;
            SELECT MAX(amount) final,SUM(amount) total,COUNT(*) n FROM audit;
        """, [(decimal.Decimal("1.75"),decimal.Decimal("5.5"),4)], [("final","NUMERIC"),("total","NUMERIC"),("n","INTEGER")]),
        ("temp_alter", """
            CREATE TEMP TABLE t AS SELECT 1 id,10 v UNION ALL SELECT 2,20;
            ALTER TABLE t ADD COLUMN note STRING;
            UPDATE t SET note=CONCAT('id=',CAST(id AS STRING)) WHERE TRUE;
            ALTER TABLE t RENAME COLUMN v TO amount;
            SELECT id,amount,note FROM t ORDER BY id;
        """, [(1,10,"id=1"),(2,20,"id=2")], [("id","INTEGER"),("amount","INTEGER"),("note","STRING")]),
        ("for_nested", """
            DECLARE total INT64 DEFAULT 0; DECLARE n INT64 DEFAULT 0;
            CREATE TEMP TABLE chosen AS SELECT 0 value WHERE FALSE;
            FOR r IN (SELECT x FROM UNNEST([1,2,3,4]) x ORDER BY x) DO
              IF MOD(r.x,2)=0 THEN SET total=total+r.x; INSERT INTO chosen SELECT r.x;
              ELSE SET n=n+1; END IF;
            END FOR;
            SELECT total AS total,n AS n,SUM(value) AS checked,COUNT(*) AS selected FROM chosen;
        """, [(6,2,6,2)], [("total","INTEGER"),("n","INTEGER"),("checked","INTEGER"),("selected","INTEGER")]),
        ("persistent_dml", f"""
            INSERT INTO `{table}` VALUES (1,5),(2,10),(3,15);
            DELETE FROM `{table}` WHERE id=2;
            INSERT INTO `{table}` SELECT 4,SUM(v) FROM `{table}`;
            MERGE `{table}` t USING (SELECT 1 id,2 delta UNION ALL SELECT 5,25) s
              ON t.id=s.id WHEN MATCHED THEN UPDATE SET v=t.v+s.delta
              WHEN NOT MATCHED THEN INSERT(id,v) VALUES(s.id,s.delta);
            SELECT id,v,SUM(v) OVER(ORDER BY id) AS running FROM `{table}` ORDER BY id;
        """, [(1,7,7),(3,15,22),(4,20,42),(5,25,67)], [("id","INTEGER"),("v","INTEGER"),("running","INTEGER")]),
    ]
    for name, sql, expected_rows, expected_schema in cases:
        try:
            result = client.query(sql).result()
        except Exception as exc:
            exc.add_note(name)
            raise
        rows = [tuple(row.values()) for row in result]
        schema = [(field.name, field.field_type) for field in result.schema]
        assert (rows, schema) == (expected_rows, expected_schema), (name, rows, schema)
    assert [(f.name, f.field_type) for f in client.get_table(table).schema] == [("id", "INTEGER"), ("v", "INTEGER")]
    assert [(r.id, r.v) for r in client.query(f"SELECT * FROM `{table}` ORDER BY id").result()] == [(1,7),(3,15),(4,20),(5,25)]
