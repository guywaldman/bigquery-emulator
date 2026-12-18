use bq_engine::Engine;
use std::time::{Duration, Instant};

fn median(engine: &Engine, sql: &str) -> Duration {
    for _ in 0..5 {
        engine.query("bench", sql, &Default::default()).unwrap();
    }
    let mut samples = Vec::with_capacity(30);
    for _ in 0..30 {
        let start = Instant::now();
        let result = engine.query("bench", sql, &Default::default()).unwrap();
        assert_eq!(result.rows[0]["payload"], 3_703_701);
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn main() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset(
            "bench",
            serde_json::json!({"datasetReference":{"datasetId":"d"}}),
        )
        .unwrap();
    engine.query("bench", "CREATE TABLE `bench.d.items` AS SELECT (i * 1000003) % 2000000 AS id, ((i * 1000003) % 2000000) * 3 AS payload FROM range(2000000) AS t(i)", &Default::default()).unwrap();
    let sql = "SELECT payload FROM `bench.d.items` WHERE id = 1234567";
    let before = median(&engine, sql);
    engine
        .query(
            "bench",
            "CREATE SEARCH INDEX ix ON `bench.d.items` (id)",
            &Default::default(),
        )
        .unwrap();
    let plan = engine
        .query(
            "bench",
            &format!("EXPLAIN ANALYZE {sql}"),
            &Default::default(),
        )
        .unwrap();
    let plan = format!("{:?}", plan.rows);
    assert!(plan.contains("Index Scan"), "expected index scan: {plan}");
    let after = median(&engine, sql);
    println!("2,000,000 rows, 30 warm lookups, median: scan {before:?}, index {after:?}");
    println!("EXPLAIN ANALYZE confirmed Index Scan");
}
