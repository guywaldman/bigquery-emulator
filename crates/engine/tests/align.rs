use bq_engine::Engine;
use serde_json::json;

#[test]
fn align_fixed_period_respects_origin_and_partition() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:20+00' AS ts, 'a' AS k UNION ALL SELECT TIMESTAMP '2020-01-01 00:01:20+00', 'a' UNION ALL SELECT TIMESTAMP '2020-01-01 00:00:40+00', 'b' UNION ALL SELECT TIMESTAMP '2020-01-01 00:02:10+00', 'b') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH PARTITION BY k) ORDER BY k, ts";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"k":"a","ts":"1577836860.000000000"}),
            json!({"k":"b","ts":"1577836860.000000000"}),
            json!({"k":"b","ts":"1577836920.000000000"})
        ]
    );
}

#[test]
fn align_uses_exact_floor_before_origin_and_preserves_empty_input() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_MICROS(ts) AS us FROM (SELECT TIMESTAMP '1969-12-31 23:59:59.999995+00' ts UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:00.000005+00') ALIGN (TIMESTAMP ts PERIOD INTERVAL 3 MICROSECOND ORIGIN EPOCH) ORDER BY us";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"us":-3}), json!({"us":0}), json!({"us":3})]
    );
    let q = "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' AS ts WHERE FALSE) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH)";
    let r = e.query("p", q, &json!({})).unwrap();
    assert!(r.rows.is_empty());
    assert_eq!(r.schema["fields"][0]["type"], "TIMESTAMP");
}

#[test]
fn align_rejects_duplicate_null_or_unbounded_input() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts UNION ALL SELECT TIMESTAMP '2020-01-01 00:00:00+00') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE)",
        "SELECT * FROM (SELECT CAST(NULL AS TIMESTAMP) ts) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE)",
        "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts) ALIGN (TIMESTAMP ts PERIOD INTERVAL 0 SECOND)",
        "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts UNION ALL SELECT TIMESTAMP '2020-02-01 00:00:00+00') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 SECOND)",
    ] {
        assert!(e.query("p", q, &json!({})).is_err(), "{q}");
    }
}

#[test]
fn align_metrics_prune_empty_windows_and_support_multiple_offsets() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT k, requests, avg_x, UNIX_SECONDS(ts) AS t FROM (SELECT TIMESTAMP '2020-01-01 00:00:20+00' ts, 10 x, 'a' k UNION ALL SELECT TIMESTAMP '2020-01-01 00:03:20+00', 20, 'a') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH PARTITION BY k METRICS SUM(x) WITHIN (1 PERIOD PRECEDING) AS requests, AVG(x) WITHIN (2 PERIOD PRECEDING) AS avg_x) ORDER BY t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"k":"a","requests":10,"avg_x":10.0,"t":1577836860}),
            json!({"k":"a","requests":null,"avg_x":10.0,"t":1577836920}),
            json!({"k":"a","requests":20,"avg_x":20.0,"t":1577837040}),
            json!({"k":"a","requests":null,"avg_x":20.0,"t":1577837100})
        ]
    );
}

#[test]
fn align_metrics_following_fractional_and_interval_windows() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_SECONDS(ts) t, p, f, both_values, half_value, by_interval FROM (SELECT TIMESTAMP '1970-01-01 00:00:00+00' ts, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:30+00', 2 UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:00+00', 4) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (1 PERIOD PRECEDING) AS p, SUM(x) WITHIN (1 PERIOD FOLLOWING) AS f, SUM(x) WITHIN (RANGE FROM 1 PERIOD PRECEDING TO 1 PERIOD FOLLOWING) AS both_values, SUM(x) WITHIN (0.5 PERIOD PRECEDING) AS half_value, SUM(x) WITHIN (INTERVAL 1 MINUTE PRECEDING) AS by_interval) ORDER BY t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"t":-60,"p":null,"f":1,"both_values":1,"half_value":null,"by_interval":null}),
            json!({"t":0,"p":1,"f":6,"both_values":7,"half_value":1,"by_interval":1}),
            json!({"t":60,"p":6,"f":null,"both_values":6,"half_value":4,"by_interval":6})
        ]
    );
}

#[test]
fn align_bounds_total_generation_across_partitions() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT * FROM (SELECT TIMESTAMP '1970-01-01 00:00:00+00' ts, 'a' k UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:00.600000+00', 'a' UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:00+00', 'b' UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:00.600000+00', 'b') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MICROSECOND PARTITION BY k)";
    assert!(e.query("p", q, &json!({})).is_err());
}

#[test]
fn align_exact_inputs() {
    let e = Engine::open(None).unwrap();
    let src = "(SELECT TIMESTAMP '2020-01-01 00:00:20+00' AS ts, 'job_A' AS k UNION ALL SELECT TIMESTAMP '2020-01-01 00:00:40+00','job_A' UNION ALL SELECT TIMESTAMP '2020-01-01 00:01:00+00','job_A' UNION ALL SELECT TIMESTAMP '2020-01-01 00:01:30+00','job_A' UNION ALL SELECT TIMESTAMP '2020-01-01 00:02:00+00','job_B' UNION ALL SELECT TIMESTAMP '2020-01-01 00:02:40+00','job_B')";
    let cases = [
        (
            "PERIOD INTERVAL 1 MINUTE ORIGIN TIMESTAMP '2020-01-01 00:00:30+00'",
            vec![
                json!({"k":"job_A","t":1577836830}),
                json!({"k":"job_B","t":1577836950}),
            ],
        ),
        (
            "PERIOD TIMESTAMP '2020-01-01 00:01:10+00' - TIMESTAMP '2020-01-01 00:00:40+00' ORIGIN EPOCH",
            vec![
                json!({"k":"job_A","t":1577836830}),
                json!({"k":"job_A","t":1577836860}),
                json!({"k":"job_B","t":1577836920}),
                json!({"k":"job_B","t":1577836950}),
            ],
        ),
        (
            "PERIOD MAKE_INTERVAL(minute => 1, second => 20) ORIGIN EPOCH",
            vec![json!({"k":"job_A","t":1577836880})],
        ),
    ];
    for (clause, expected) in cases {
        let q = format!(
            "SELECT k, UNIX_SECONDS(ts) AS t FROM {src} ALIGN (TIMESTAMP ts {clause} PARTITION BY k) ORDER BY k,t"
        );
        assert_eq!(
            e.query("p", &q, &json!({})).unwrap().rows,
            expected,
            "{clause}"
        );
    }
}

#[test]
fn align_output_bounds_are_half_open_and_choose_default_origin() {
    let e = Engine::open(None).unwrap();
    let src = "(SELECT TIMESTAMP '1970-01-01 00:00:20+00' ts, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:30+00', 2)";
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 30 SECOND ORIGIN EPOCH OUTPUT WITHIN RANGE FROM TIMESTAMP '1970-01-01 00:01:00+00' TO TIMESTAMP '1970-01-01 00:01:30+00') ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":60})]
    );
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, s FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE OUTPUT WITHIN RANGE TO TIMESTAMP '1970-01-01 00:02:15+00' METRICS SUM(x) WITHIN (1 PERIOD PRECEDING) AS s) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":75,"s":1})]
    );
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE OUTPUT WITHIN RANGE FROM TIMESTAMP '1970-01-01 00:00:00+00' TO TIMESTAMP '1970-01-01 00:02:15+00') ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":75})]
    );
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, s FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH OUTPUT WITHIN RANGE FROM TIMESTAMP '1970-01-01 00:00:00+00' TO TIMESTAMP '1970-01-01 00:03:00+00' METRICS SUM(x) WITHIN () AS s) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":60,"s":3})]
    );
}

#[test]
fn align_composes_estimators_and_preserves_nonnull_wrappers() {
    let e = Engine::open(None).unwrap();
    let src = "(SELECT TIMESTAMP '1970-01-01 00:00:10+00' ts, 10 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:02:10+00', 20)";
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, a, b FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS NULLIF(SUM(x) WITHIN (1 PERIOD PRECEDING), 10) AS a, NULLIF(SUM(x) WITHIN (2 PERIOD PRECEDING), 10) AS b) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![
            json!({"t":180,"a":20,"b":20}),
            json!({"t":240,"a":null,"b":20})
        ]
    );
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, n FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (1 PERIOD PRECEDING) IS NULL AS n) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![
            json!({"t":60,"n":false}),
            json!({"t":120,"n":true}),
            json!({"t":180,"n":false})
        ]
    );
}

#[test]
fn align_both_preceding_and_following_bounds() {
    let e = Engine::open(None).unwrap();
    let src = "(SELECT TIMESTAMP '1970-01-01 00:00:40+00' ts, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:20+00', 2)";
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, s FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (RANGE FROM INTERVAL 90 SECOND PRECEDING TO INTERVAL 1 MINUTE PRECEDING) AS s) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":120,"s":1})]
    );
    let q = format!(
        "SELECT UNIX_SECONDS(ts) t, s FROM {src} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (RANGE FROM INTERVAL 1 MINUTE FOLLOWING TO INTERVAL 90 SECOND FOLLOWING) AS s) ORDER BY t"
    );
    assert_eq!(
        e.query("p", &q, &json!({})).unwrap().rows,
        vec![json!({"t":0,"s":2})]
    );
}

#[test]
fn align_origin_can_use_timestamp_add_on_a_string_literal() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_SECONDS(ts) t FROM (SELECT TIMESTAMP '2020-01-01 00:00:20+00' ts UNION ALL SELECT TIMESTAMP '2020-01-01 00:01:30+00') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN TIMESTAMP_ADD('2020-01-01 00:00:00+00', INTERVAL 1 DAY))";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"t":1577836860})]
    );
}

#[test]
fn align_partitions_by_expressions_and_uses_alias_in_metrics() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT job_cell, total, UNIX_SECONDS(ts) t FROM (SELECT TIMESTAMP '1970-01-01 00:00:20+00' ts, 'a' job, 'one' cell, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:40+00', 'a','one',2 UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:20+00','b','two',4) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH PARTITION BY CONCAT(job,'_',cell) AS job_cell METRICS CONCAT(job_cell, '_', CAST(SUM(x) WITHIN (1 PERIOD PRECEDING) AS STRING)) AS total) ORDER BY job_cell,t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"job_cell":"a_one","total":"a_one_3","t":60}),
            json!({"job_cell":"b_two","total":"b_two_4","t":120})
        ]
    );
}

#[test]
fn align_estimator_accepts_scalar_expressions() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_SECONDS(ts) t, weighted FROM (SELECT TIMESTAMP '1970-01-01 00:00:20+00' ts, 1 x, 'a' k UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:40+00', 2, 'a' UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:20+00', 4, 'b') ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH PARTITION BY k METRICS SUM(x * IF(k='a',2,1)) WITHIN (1 PERIOD PRECEDING) AS weighted) ORDER BY t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"t":60,"weighted":6}), json!({"t":120,"weighted":4})]
    );
}

#[test]
fn align_first_last_keep_nulls_and_use_timestamp_order() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_SECONDS(ts) t, f, l, n FROM (SELECT TIMESTAMP '1970-01-01 00:00:30+00' ts, 10 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:50+00', NULL UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:10+00', NULL UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:10+00', 30 UNION ALL SELECT TIMESTAMP '1970-01-01 00:00:50+00', 20) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS FIRST_VALUE(x) WITHIN (1 PERIOD PRECEDING) AS f, LAST_VALUE(x) WITHIN (1 PERIOD PRECEDING) AS l, COUNT(*) WITHIN (2 PERIOD PRECEDING) AS n) ORDER BY t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"t":60,"f":null,"l":20,"n":3}),
            json!({"t":120,"f":30,"l":null,"n":5}),
            json!({"t":180,"f":null,"l":null,"n":2})
        ]
    );
}

#[test]
fn align_one_sided_and_fixed_windows_use_reference_extent() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT UNIX_SECONDS(ts) t, p, f, all_values FROM (SELECT TIMESTAMP '1970-01-01 00:00:10+00' ts, 1 x UNION ALL SELECT TIMESTAMP '1970-01-01 00:01:10+00', 2) ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE ORIGIN EPOCH METRICS SUM(x) WITHIN (UNBOUNDED PRECEDING) AS p, SUM(x) WITHIN (RANGE TO UNBOUNDED FOLLOWING) AS f, SUM(x) WITHIN () AS all_values) ORDER BY t";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"t":0,"p":null,"f":3,"all_values":3}),
            json!({"t":60,"p":1,"f":2,"all_values":3}),
            json!({"t":120,"p":3,"f":null,"all_values":3})
        ]
    );
}

#[test]
fn align_validates_period_for_empty_input() {
    let e = Engine::open(None).unwrap();
    let source = "SELECT * FROM (SELECT TIMESTAMP '2020-01-01 00:00:00+00' ts WHERE FALSE)";
    for period in [
        "INTERVAL 0 SECOND",
        "INTERVAL -1 SECOND",
        "CAST(NULL AS INTERVAL)",
    ] {
        let q = format!("{source} ALIGN (TIMESTAMP ts PERIOD {period})");
        assert!(e.query("p", &q, &json!({})).is_err(), "{period}");
    }
    let q = format!("{source} ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 SECOND)");
    assert!(e.query("p", &q, &json!({})).unwrap().rows.is_empty());
}
