use bq_engine::Engine;
use serde_json::json;

#[test]
fn interval_extract_and_construction() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT EXTRACT(YEAR FROM INTERVAL 14 MONTH) AS y, EXTRACT(MONTH FROM INTERVAL 14 MONTH) AS m";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"y":1,"m":2})]
    );
    let q = "SELECT EXTRACT(YEAR FROM INTERVAL -14 MONTH) AS y, EXTRACT(MONTH FROM INTERVAL -14 MONTH) AS m, EXTRACT(DAY FROM INTERVAL -3 DAY) AS d, EXTRACT(HOUR FROM INTERVAL -25 HOUR) AS h, EXTRACT(MINUTE FROM INTERVAL -61 MINUTE) AS mi, EXTRACT(SECOND FROM INTERVAL -61 SECOND) AS s";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"y":-1,"m":-2,"d":-3,"h":-25,"mi":-1,"s":-1})]
    );
    let result = e.query("p", "SELECT EXTRACT(SECOND FROM INTERVAL '0:0:1.123456' HOUR TO SECOND) AS s, EXTRACT(MICROSECOND FROM INTERVAL '0:0:1.123456' HOUR TO SECOND) AS us", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"s":1,"us":123456})]);
}

#[test]
fn interval_constructors_and_range_intersection() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT EXTRACT(YEAR FROM MAKE_INTERVAL(year => 1, month => 2)) AS y, EXTRACT(MONTH FROM MAKE_INTERVAL(year => 1, month => 2)) AS m, CAST(DATE '2024-01-31' + INTERVAL '1-1' YEAR TO MONTH AS DATE) AS d", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"y":1,"m":2,"d":"2025-02-28"})]);
    let result = e.query("p", "SELECT RANGE_START(RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-03-01)', RANGE<DATE> '[2024-02-01, UNBOUNDED)')) AS s, RANGE_END(RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-03-01)', RANGE<DATE> '[2024-02-01, UNBOUNDED)')) AS e", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"s":"2024-02-01","e":"2024-03-01"})]
    );
    assert!(e.query("p", "SELECT RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-02-01)', RANGE<DATE> '[2024-02-01, 2024-03-01)')", &json!({})).is_err());
    let result = e.query("p", "SELECT SAFE.RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-02-01)', RANGE<DATE> '[2024-02-01, 2024-03-01)') AS r", &json!({})).unwrap();
    assert_eq!(result.rows, vec![json!({"r":null})]);
    assert!(e.query("p", "SELECT RANGE_INTERSECT(RANGE<DATE> '[2024-01-01, 2024-02-01)', RANGE<DATETIME> '[2024-01-01, 2024-02-01)')", &json!({})).is_err());
}

#[test]
fn temporal_buckets_use_1950_origin_and_floor_before_origin() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT DATE_BUCKET(DATE '1950-01-04', INTERVAL 2 DAY) AS a, DATE_BUCKET(DATE '1949-12-31', INTERVAL 2 DAY) AS b, DATE_BUCKET(DATE '2024-01-10', INTERVAL 7 DAY, DATE '2024-01-01') AS c, FORMAT_DATETIME('%H:%M:%S', DATETIME_BUCKET(DATETIME '2024-01-01 12:37:42', INTERVAL 15 MINUTE)) AS d, UNIX_SECONDS(TIMESTAMP_BUCKET(TIMESTAMP '1970-01-01 00:01:29+00', INTERVAL 30 SECOND)) AS e, UNIX_SECONDS(TIMESTAMP_BUCKET(TIMESTAMP '1969-12-31 23:59:59+00', INTERVAL 30 SECOND, TIMESTAMP '1970-01-01 00:00:00+00')) AS f", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":"1950-01-03","b":"1949-12-30","c":"2024-01-08","d":"12:30:00","e":60,"f":-30})
        ]
    );
    assert!(
        e.query(
            "p",
            "SELECT DATE_BUCKET(DATE '2024-01-01', INTERVAL 0 DAY)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn generate_date_ranges_with_optional_partial_segment() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT GENERATE_RANGE_ARRAY(RANGE<DATE> '[2024-01-01, 2024-01-06)', INTERVAL 2 DAY) AS a, GENERATE_RANGE_ARRAY(RANGE<DATE> '[2024-01-01, 2024-01-06)', INTERVAL 2 DAY, FALSE) AS b", &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":[{"start":"2024-01-01","end":"2024-01-03"},{"start":"2024-01-03","end":"2024-01-05"},{"start":"2024-01-05","end":"2024-01-06"}],"b":[{"start":"2024-01-01","end":"2024-01-03"},{"start":"2024-01-03","end":"2024-01-05"}]})
        ]
    );
    assert_eq!(result.schema["fields"][0]["type"], "RANGE");
    assert!(
        e.query(
            "p",
            "SELECT GENERATE_RANGE_ARRAY(RANGE<DATE> '[2024-01-01, 2024-01-06)', INTERVAL 0 DAY)",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn generate_datetime_and_timestamp_ranges() {
    let e = Engine::open(None).unwrap();
    let result = e.query("p", "SELECT GENERATE_RANGE_ARRAY(RANGE<DATETIME> '[2024-01-01 00:00:00, 2024-01-01 00:05:00)', INTERVAL 2 MINUTE, FALSE) AS d, GENERATE_RANGE_ARRAY(RANGE<TIMESTAMP> '[2024-01-01 00:00:00+00, 2024-01-01 00:05:00+00)', INTERVAL 2 MINUTE) AS t", &json!({})).unwrap();
    assert_eq!(result.rows[0]["d"].as_array().unwrap().len(), 2);
    assert_eq!(result.rows[0]["t"].as_array().unwrap().len(), 3);
    assert_eq!(result.rows[0]["d"][0]["start"], "2024-01-01T00:00:00");
    assert_eq!(result.rows[0]["d"][1]["end"], "2024-01-01T00:04:00");
    assert_eq!(result.rows[0]["t"][2]["end"], "2024-01-01T00:05:00Z");
}

#[test]
fn justify_interval_parts_and_signs() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT EXTRACT(MONTH FROM JUSTIFY_INTERVAL(INTERVAL 720 HOUR)) AS a, EXTRACT(MONTH FROM JUSTIFY_INTERVAL(INTERVAL -720 HOUR)) AS b, EXTRACT(DAY FROM JUSTIFY_HOURS(INTERVAL 47 HOUR)) AS c, EXTRACT(HOUR FROM JUSTIFY_HOURS(INTERVAL 47 HOUR)) AS d, EXTRACT(MONTH FROM JUSTIFY_DAYS(INTERVAL 370 DAY)) AS e, EXTRACT(DAY FROM JUSTIFY_DAYS(INTERVAL 370 DAY)) AS f, EXTRACT(MONTH FROM JUSTIFY_INTERVAL(INTERVAL '1-2 -12 -40:5:6.789' YEAR TO SECOND)) AS g, EXTRACT(DAY FROM JUSTIFY_INTERVAL(INTERVAL '1-2 -12 -40:5:6.789' YEAR TO SECOND)) AS h, EXTRACT(HOUR FROM JUSTIFY_INTERVAL(INTERVAL '1-2 -12 -40:5:6.789' YEAR TO SECOND)) AS i";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![json!({"a":1,"b":-1,"c":1,"d":23,"e":0,"f":10,"g":1,"h":16,"i":7})]
    );
}

#[test]
fn range_sessionize_meets_and_overlaps() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT 1 AS id, RANGE<DATE> '[2024-01-01, 2024-01-03)' AS r UNION ALL SELECT 2, RANGE<DATE> '[2024-01-03, 2024-01-05)') SELECT id, RANGE_START(session_range) AS s, RANGE_END(session_range) AS e FROM RANGE_SESSIONIZE(TABLE t, 'r', []) ORDER BY id";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"id":1,"s":"2024-01-01","e":"2024-01-05"}),
            json!({"id":2,"s":"2024-01-01","e":"2024-01-05"})
        ]
    );
}

#[test]
fn sessionize_partitions_nested_ranges_and_modes() {
    let e = Engine::open(None).unwrap();
    let base = "WITH t AS (SELECT 1 AS id, 'a' AS p, RANGE<DATE> '[2024-01-01, 2024-01-10)' AS r UNION ALL SELECT 2, 'a', RANGE<DATE> '[2024-01-02, 2024-01-03)' UNION ALL SELECT 3, 'a', RANGE<DATE> '[2024-01-10, 2024-01-12)' UNION ALL SELECT 4, 'b', RANGE<DATE> '[2024-01-02, UNBOUNDED)' UNION ALL SELECT 5, 'b', RANGE<DATE> '[2024-02-01, 2024-02-03)')";
    for (mode, third_start) in [("MEETS", "2024-01-01"), ("OVERLAPS", "2024-01-10")] {
        let sql = format!(
            "{base} SELECT id, RANGE_START(session_range) AS s, RANGE_END(session_range) AS e FROM RANGE_SESSIONIZE(TABLE t, 'r', ['p'], '{mode}') ORDER BY id"
        );
        let result = e.query("p", &sql, &json!({})).unwrap();
        assert_eq!(result.rows[0]["s"], "2024-01-01");
        assert_eq!(result.rows[1]["s"], "2024-01-01");
        assert_eq!(result.rows[2]["s"], third_start);
        assert_eq!(result.rows[3]["s"], "2024-01-02");
        assert_eq!(result.rows[4]["s"], "2024-01-02");
        assert!(result.rows[3]["e"].is_null());
        assert!(result.rows[4]["e"].is_null());
    }
}

#[test]
fn sessionize_preserves_null_range_and_other_columns() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT 1 AS id, IF(FALSE, RANGE<DATE> '[2024-01-01, 2024-01-02)', NULL) AS r, 9 AS bq_new UNION ALL SELECT 2, RANGE<DATE> '[UNBOUNDED, 2024-01-02)', 8 UNION ALL SELECT 3, RANGE<DATE> '[2024-01-02, 2024-01-03)', 7) SELECT id, bq_new, session_range FROM RANGE_SESSIONIZE(TABLE t, 'r', []) ORDER BY id";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows[0],
        json!({"id":1,"bq_new":9,"session_range":null})
    );
    assert_eq!(
        result.rows[1]["session_range"],
        json!({"start":null,"end":"2024-01-03"})
    );
    assert_eq!(
        result.rows[2]["session_range"],
        result.rows[1]["session_range"]
    );
    assert_eq!(result.schema["fields"][2]["type"], "RANGE");
}

#[test]
fn sessionize_physical_table_and_subquery_inputs() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query(
        "p",
        "CREATE TABLE `p.d.ranges` AS SELECT 7 AS id, RANGE<DATE> '[2024-01-01, 2024-01-03)' AS r",
        &json!({}),
    )
    .unwrap();
    for source in ["TABLE `p.d.ranges`", "(SELECT * FROM `p.d.ranges`)"] {
        let sql = format!(
            "SELECT id, RANGE_START(session_range) AS s FROM RANGE_SESSIONIZE({source}, 'r', [])"
        );
        assert_eq!(
            e.query("p", &sql, &json!({})).unwrap().rows,
            vec![json!({"id":7,"s":"2024-01-01"})]
        );
    }
    for sql in [
        "SELECT * FROM RANGE_SESSIONIZE(TABLE t, '\'', [])",
        "SELECT * FROM RANGE_SESSIONIZE(TABLE t, 'r', [], 'BAD')",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err());
    }
}

#[test]
fn sessionize_timestamp_and_datetime_ranges() {
    let e = Engine::open(None).unwrap();
    for (kind, start, middle, end) in [
        (
            "DATETIME",
            "2024-01-01 00:00:00",
            "2024-01-01 00:01:00",
            "2024-01-01 00:02:00",
        ),
        (
            "TIMESTAMP",
            "2024-01-01 00:00:00+00",
            "2024-01-01 00:01:00+00",
            "2024-01-01 00:02:00+00",
        ),
    ] {
        let q = format!(
            "WITH t AS (SELECT 1 AS id, RANGE<{kind}> '[{start}, {middle})' AS r UNION ALL SELECT 2, RANGE<{kind}> '[{middle}, {end})') SELECT id, session_range FROM RANGE_SESSIONIZE(TABLE t, 'r', []) ORDER BY id"
        );
        let result = e.query("p", &q, &json!({})).unwrap();
        assert_eq!(result.rows.len(), 2);
        let suffix = if kind == "TIMESTAMP" { "Z" } else { "" };
        assert_eq!(
            result.rows[0]["session_range"],
            json!({"start":format!("2024-01-01T00:00:00{suffix}"),"end":format!("2024-01-01T00:02:00{suffix}")})
        );
        assert_eq!(
            result.rows[0]["session_range"],
            result.rows[1]["session_range"]
        );
        assert_eq!(result.schema["fields"][1]["type"], "RANGE");
        assert_eq!(result.schema["fields"][1]["rangeElementType"]["type"], kind);
    }
}

#[test]
fn gap_fill_partitioned_linear_and_locf() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT DATETIME '2024-01-01 00:00:00' AS ts, 'a' AS p, 10 AS v, 'x' AS s UNION ALL SELECT DATETIME '2024-01-01 00:02:00','a',20,'y' UNION ALL SELECT DATETIME '2024-01-01 00:01:00','b',30,'z') SELECT * FROM GAP_FILL(TABLE t, ts_column => 'ts', bucket_width => INTERVAL 1 MINUTE, partitioning_columns => ['p'], value_columns => [('v','linear'),('s','locf')]) ORDER BY p,ts";
    let result = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"ts":"2024-01-01T00:00:00","p":"a","v":10,"s":"x"}),
            json!({"ts":"2024-01-01T00:01:00","p":"a","v":15,"s":"x"}),
            json!({"ts":"2024-01-01T00:02:00","p":"a","v":20,"s":"y"}),
            json!({"ts":"2024-01-01T00:01:00","p":"b","v":30,"s":"z"})
        ]
    );
}

#[test]
fn gap_fill_nulls_and_temporal_types() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT DATE '2024-01-01' ts, 1 v UNION ALL SELECT DATE '2024-01-03', NULL UNION ALL SELECT DATE '2024-01-05', 5) SELECT * FROM GAP_FILL(TABLE t, ts_column => 'ts', bucket_width => INTERVAL 1 DAY, value_columns => [('v','locf')], ignore_null_values => FALSE) ORDER BY ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"ts":"2024-01-01","v":1}),
            json!({"ts":"2024-01-02","v":1}),
            json!({"ts":"2024-01-03","v":null}),
            json!({"ts":"2024-01-04","v":null}),
            json!({"ts":"2024-01-05","v":5})
        ]
    );
    assert_eq!(r.schema["fields"][0]["type"], "DATE");
    let q = "WITH t AS (SELECT TIMESTAMP '1970-01-01 00:00:00+00' ts, 0 v UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:00+00', 6) SELECT * FROM GAP_FILL(TABLE t, ts_column => 'ts', bucket_width => INTERVAL 30 SECOND, value_columns => [('v','linear')], origin => TIMESTAMP '1970-01-01 00:00:00+00') ORDER BY ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[1], json!({"ts":"30.000000000","v":3}));
    assert_eq!(r.schema["fields"][0]["type"], "TIMESTAMP");
}

#[test]
fn gap_fill_default_columns() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT 1 v, DATE '2024-01-01' ts, 'x' label UNION ALL SELECT 3, DATE '2024-01-03', 'z') SELECT * FROM GAP_FILL(TABLE t, ts_column => 'ts', bucket_width => INTERVAL 1 DAY) ORDER BY ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.schema["fields"][0]["name"], "ts");
    assert_eq!(r.schema["fields"][1]["name"], "v");
    assert_eq!(
        r.rows,
        vec![
            json!({"ts":"2024-01-01","v":1,"label":"x"}),
            json!({"ts":"2024-01-02","v":null,"label":null}),
            json!({"ts":"2024-01-03","v":3,"label":"z"})
        ]
    );
}

#[test]
fn gap_fill_partitioned_defaults_and_bounds() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT DATE '2024-01-01' ts, CAST(NULL AS STRING) p, 1 v UNION ALL SELECT DATE '2024-01-03',NULL,3) SELECT * FROM GAP_FILL(TABLE t, ts_column => 'ts', bucket_width => INTERVAL 1 DAY, partitioning_columns => ['p']) ORDER BY ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"ts":"2024-01-01","p":null,"v":1}),
            json!({"ts":"2024-01-02","p":null,"v":null}),
            json!({"ts":"2024-01-03","p":null,"v":3})
        ]
    );
    for q in [
        "WITH t AS (SELECT DATE '2024-01-01' ts,1 v UNION ALL SELECT DATE '9999-01-01',2) SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','locf')])",
        "WITH t AS (SELECT DATE '2024-01-01' ts,1 v) SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 0 DAY, value_columns=>[('v','locf')])",
    ] {
        assert!(e.query("p", q, &json!({})).is_err());
    }
}

#[test]
fn gap_fill_off_grid_and_validation() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT DATETIME '2023-11-01 09:34:01' ts, 74 v UNION ALL SELECT DATETIME '2023-11-01 09:36:00', 77 UNION ALL SELECT DATETIME '2023-11-01 09:38:01', 80) SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 MINUTE, value_columns=>[('v','linear')]) ORDER BY ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"ts":"2023-11-01T09:35:00","v":75}),
            json!({"ts":"2023-11-01T09:36:00","v":77}),
            json!({"ts":"2023-11-01T09:37:00","v":78}),
            json!({"ts":"2023-11-01T09:38:00","v":80})
        ]
    );
    let duplicate = "WITH t AS (SELECT DATE '2024-01-01' ts,1 v UNION ALL SELECT DATE '2024-01-01',2) SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','locf')])";
    assert!(e.query("p", duplicate, &json!({})).is_err());
}

#[test]
fn gap_fill_null_policy_and_null_method() {
    let e = Engine::open(None).unwrap();
    let base = "WITH t AS (SELECT DATE '2024-01-01' ts, 1 v UNION ALL SELECT DATE '2024-01-03', NULL UNION ALL SELECT DATE '2024-01-05', 5)";
    let sql = format!(
        "{base} SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','linear')]) ORDER BY ts"
    );
    let r = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|row| row["v"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(2), json!(3), json!(4), json!(5)]
    );
    let sql = format!(
        "{base} SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','linear')], ignore_null_values=>FALSE) ORDER BY ts"
    );
    let r = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|row| row["v"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(null), json!(null), json!(null), json!(5)]
    );
    let sql = format!(
        "{base} SELECT * FROM GAP_FILL(TABLE t, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','null')]) ORDER BY ts"
    );
    let r = e.query("p", &sql, &json!({})).unwrap();
    assert_eq!(
        r.rows
            .iter()
            .map(|row| row["v"].clone())
            .collect::<Vec<_>>(),
        vec![json!(1), json!(null), json!(null), json!(null), json!(5)]
    );
}

#[test]
fn month_buckets_respect_origin_day_and_time() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DATE_BUCKET(DATE '2026-11-23', INTERVAL 1 MONTH, DATE '2026-01-15') AS a, DATE_BUCKET(DATE '2024-03-30', INTERVAL 1 MONTH, DATE '2024-01-31') AS b, DATE_BUCKET(DATE '2023-12-30', INTERVAL 1 MONTH, DATE '2024-01-31') AS c, DATETIME_BUCKET(DATETIME '2024-03-15 11:59:59', INTERVAL 1 MONTH, DATETIME '2024-01-15 12:00:00') AS d";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"a":"2026-11-15","b":"2024-02-29","c":"2023-11-30","d":"2024-02-15T12:00:00"})]
    );
}

#[test]
fn gap_fill_physical_and_subquery_sources() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.query("p","CREATE TABLE `p.d.ts` AS SELECT DATE '2024-01-01' ts,1 v UNION ALL SELECT DATE '2024-01-03',3",&json!({})).unwrap();
    for source in ["TABLE `p.d.ts`", "(SELECT * FROM `p.d.ts`)"] {
        let q = format!(
            "SELECT * FROM GAP_FILL({source}, ts_column=>'ts', bucket_width=>INTERVAL 1 DAY, value_columns=>[('v','linear')]) ORDER BY ts"
        );
        assert_eq!(
            e.query("p", &q, &json!({})).unwrap().rows,
            vec![
                json!({"ts":"2024-01-01","v":1}),
                json!({"ts":"2024-01-02","v":2}),
                json!({"ts":"2024-01-03","v":3})
            ]
        );
    }
}

#[test]
fn cast_interval_string_and_invalid_inputs() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT EXTRACT(MONTH FROM CAST('1-2' AS INTERVAL)) AS m, EXTRACT(HOUR FROM SAFE_CAST('PT1H2M' AS INTERVAL)) AS h, SAFE_CAST('1' AS INTERVAL) IS NULL AS a, SAFE_CAST('P1' AS INTERVAL) IS NULL AS b, CAST(INTERVAL 1 DAY AS INTERVAL) = INTERVAL 1 DAY AS c";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"m":2,"h":1,"a":true,"b":true,"c":true})]
    );
    assert!(
        e.query("p", "SELECT CAST('1' AS INTERVAL)", &json!({}))
            .is_err()
    );
}

#[test]
fn compound_interval_literal_ranges() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(INTERVAL '-20 30' MONTH TO DAY AS STRING) a, CAST(INTERVAL '8 -20 17' MONTH TO HOUR AS STRING) b, CAST(INTERVAL '2-11 28 16:15' YEAR TO MINUTE AS STRING) c, CAST(INTERVAL '28 16' DAY TO HOUR AS STRING) d, CAST(INTERVAL '-16:15' HOUR TO MINUTE AS STRING) e, CAST(INTERVAL '-15:14.25' MINUTE TO SECOND AS STRING) f";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"a":"-1-8 30 0:0:0", "b":"0-8 -20 17:0:0", "c":"2-11 28 16:15:0", "d":"0-0 28 16:0:0", "e":"0-0 0 -16:15:0", "f":"0-0 0 -0:15:14.25"})
        ]
    );
    for sql in [
        "SELECT INTERVAL '1 2 3' MONTH TO DAY",
        "SELECT INTERVAL '1:60' HOUR TO MINUTE",
        "SELECT INTERVAL '1:2:3:4' HOUR TO SECOND",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn compound_interval_bounds_and_leading_minutes() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(INTERVAL '-100:14' MINUTE TO SECOND AS STRING) AS m, CAST(INTERVAL '2000000:0:0' HOUR TO SECOND AS STRING) AS h";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(r.rows[0]["m"], "0-0 0 -1:40:14");
    assert_eq!(r.rows[0]["h"], "0-0 0 2000000:0:0");
    for sql in [
        "SELECT INTERVAL '10000-1 0' YEAR TO DAY",
        "SELECT INTERVAL '0 3660001' MONTH TO DAY",
        "SELECT INTERVAL '87840000:0:1' HOUR TO SECOND",
    ] {
        assert!(e.query("p", sql, &json!({})).is_err(), "{sql}");
    }
}

#[test]
fn temporal_bucket_null_and_literal_arguments() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT DATE_BUCKET(NULL, INTERVAL 3 DAY) AS a, DATE_BUCKET('2020-02-15', NULL) AS b, DATE_BUCKET('2020-02-15', INTERVAL 3 DAY, NULL) AS c, DATE_BUCKET(NULL, NULL) AS d, DATE_BUCKET(NULL, NULL, NULL) AS e, DATETIME_BUCKET(NULL, NULL) AS f, TIMESTAMP_BUCKET(NULL, NULL) AS g, DATE_BUCKET('1950-01-04', INTERVAL 2 DAY) AS h";
    let result = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        result.rows,
        vec![
            json!({"a":null,"b":null,"c":null,"d":null,"e":null,"f":null,"g":null,"h":"1950-01-03"})
        ]
    );
    let types: Vec<_> = result.schema["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "DATE",
            "DATE",
            "DATE",
            "DATE",
            "DATE",
            "DATETIME",
            "TIMESTAMP",
            "DATE"
        ]
    );
    assert!(
        e.query(
            "p",
            "SELECT DATE_BUCKET(DATE '2024-01-01', INTERVAL 0 DAY)",
            &json!({})
        )
        .is_err()
    );
    assert!(
        e.query(
            "p",
            "SELECT DATE_BUCKET(CAST('2024-01-01' AS STRING), INTERVAL 1 DAY)",
            &json!({})
        )
        .is_err()
    );
}
