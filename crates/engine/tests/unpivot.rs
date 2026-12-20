use bq_engine::Engine;
use serde_json::json;

#[test]
fn unpivot_orders_values_before_labels_and_handles_partial_nulls() {
    let engine = Engine::open(None).unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE t AS SELECT 1 AS id, NULL AS a, 2 AS b, 3 AS c, 4 AS d",
            &json!({}),
        )
        .unwrap();
    let result = engine
        .query(
            "p",
            "SELECT * FROM t UNPIVOT((x, y) FOR z IN ((a,b),(c,d))) ORDER BY z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"x":null,"y":2,"z":"a_b"}),
            json!({"id":1,"x":3,"y":4,"z":"c_d"})
        ]
    );
    assert_eq!(
        result.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["id", "x", "y", "z"]
    );
    let derived = engine
        .query(
            "p",
            "SELECT * FROM (SELECT id, a, b FROM t) UNPIVOT(x FOR z IN (a,b))",
            &json!({}),
        )
        .unwrap();
    assert_eq!(derived.rows, vec![json!({"id":1,"x":2,"z":"b"})]);
    let nested = engine
        .query(
            "p",
            "SELECT * FROM (SELECT x, z FROM t UNPIVOT(x FOR z IN (a,b))) UNPIVOT(v FOR k IN (z))",
            &json!({}),
        )
        .unwrap();
    assert_eq!(nested.rows, vec![json!({"x":2,"v":"b","k":"z"})]);
    let excluded = engine
        .query(
            "p",
            "SELECT * FROM t UNPIVOT(x FOR z IN (a,b)) ORDER BY z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        excluded.rows,
        vec![json!({"id":1,"c":3,"d":4,"x":2,"z":"b"})]
    );
    let included = engine
        .query(
            "p",
            "SELECT * FROM t UNPIVOT INCLUDE NULLS (x FOR z IN (a,b)) ORDER BY z",
            &json!({}),
        )
        .unwrap();
    assert_eq!(
        included.rows,
        vec![
            json!({"id":1,"c":3,"d":4,"x":null,"z":"a"}),
            json!({"id":1,"c":3,"d":4,"x":2,"z":"b"})
        ]
    );
}

#[test]
fn pipe_unpivot_keeps_bigquery_column_order() {
    let e = bq_engine::Engine::open(None).unwrap();
    let sql = "FROM (SELECT 2000 AS year, 10 AS dogs, 12 AS cats) |> UNPIVOT (cnt FOR animal IN (dogs,cats)) |> ORDER BY cnt";
    let result = e.query("p", sql, &serde_json::json!({})).unwrap();
    let names: Vec<_> = result.schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["year", "cnt", "animal"]);
    assert_eq!(
        result.rows,
        vec![
            serde_json::json!({"year":2000,"cnt":10,"animal":"dogs"}),
            serde_json::json!({"year":2000,"cnt":12,"animal":"cats"})
        ]
    );
}
