#![cfg(not(feature = "geo"))]
use bq_engine::Engine;
use serde_json::json;

#[test]
fn opt_out_preserves_existing_user_and_geo_macros() {
    let path = std::env::temp_dir().join(format!(
        "bq-no-geo-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let db = duckdb::Connection::open(&path).unwrap();
        db.execute_batch("CREATE MACRO main.ST_X(x) AS 777; CREATE SCHEMA bq_geo; CREATE MACRO bq_geo.ST_GEOGPOINT(x,y) AS 'kept'").unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            engine
                .query("p", "SELECT ST_X(0) AS n", &json!({}))
                .unwrap()
                .rows[0]["n"],
            777
        );
        assert!(
            engine
                .query("p", "SELECT ST_GEOGPOINT(0,0)", &json!({}))
                .is_err()
        );
        assert!(
            engine
                .query("p", "SELECT CAST(NULL AS GEOGRAPHY)", &json!({}))
                .is_err()
        );
    }
    {
        let db = duckdb::Connection::open(&path).unwrap();
        let text: String = db
            .query_row("SELECT bq_geo.ST_GEOGPOINT(0,0)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(text, "kept");
    }
    std::fs::remove_file(path).unwrap();
}
