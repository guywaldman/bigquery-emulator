#![cfg(feature = "geo")]
use bq_engine::Engine;
use serde_json::json;

#[test]
fn points_distance_and_geography_storage() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    engine.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"g","type":"GEOGRAPHY"}]}})).unwrap();
    engine
        .insert("p", "d", "t", &[json!({"g":"POINT (1 0)"})])
        .unwrap();
    assert_eq!(
        engine.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["type"],
        "GEOGRAPHY"
    );
    let result=engine.query("p","SELECT ST_X(g) AS x, ST_Y(g) AS y, ST_DISTANCE(g, ST_GEOGPOINT(0,0)) AS distance, ST_DWITHIN(g, ST_GEOGPOINT(0,0), 120000) AS nearby FROM `p.d.t`",&json!({})).unwrap();
    let row = &result.rows[0];
    assert_eq!(row["x"], 1.0);
    assert_eq!(row["y"], 0.0);
    assert!((row["distance"].as_f64().unwrap() - 111195.0802).abs() < 0.01);
    assert_eq!(row["nearby"], true);
    let result=engine.query("p","SELECT ST_X(ST_GEOGPOINT(181,20)) AS x, ST_GEOGFROMTEXT('POINT (10 20)') AS wkt, ST_GEOGFROMGEOJSON('{\"type\":\"Point\",\"coordinates\":[10,20]}') AS geojson, ST_GEOGPOINT(NULL, 1) AS nil",&json!({})).unwrap();
    assert_eq!(result.rows[0]["x"], -179.0);
    assert_eq!(result.rows[0]["wkt"], "POINT(10 20)");
    assert_eq!(result.rows[0]["geojson"], "POINT(10 20)");
    assert!(result.rows[0]["nil"].is_null());
    assert!(
        engine
            .query("p", "SELECT ST_GEOGPOINT(0,91)", &json!({}))
            .is_err()
    );
    assert!(
        engine
            .insert(
                "p",
                "d",
                "t",
                &[json!({"g":"POINT (0 2)"}), json!({"g":"POINT (0 91)"})]
            )
            .is_err()
    );
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        1
    );

    assert!(
        engine
            .query("p", "SELECT ST_GEOGFROMTEXT('POINT (0 91)')", &json!({}))
            .is_err()
    );
}

#[test]
fn polygon_point_boundary_and_unsupported_cases() {
    let engine = Engine::open(None).unwrap();
    let sql = "SELECT ST_CONTAINS('POLYGON ((0 0,4 0,4 4,0 4,0 0))', ST_GEOGPOINT(1,1)) AS inside, ST_CONTAINS('POLYGON ((0 0,4 0,4 4,0 4,0 0))', ST_GEOGPOINT(0,1)) AS boundary, ST_INTERSECTS('POLYGON ((0 0,4 0,4 4,0 4,0 0))', ST_GEOGPOINT(0,1)) AS intersects";
    let row = &engine.query("p", sql, &json!({})).unwrap().rows[0];
    assert_eq!(row["inside"], true);
    assert_eq!(row["boundary"], false);
    assert_eq!(row["intersects"], true);
    assert!(engine.query("p","SELECT ST_CONTAINS('POLYGON ((179 0,-179 0,-179 2,179 2,179 0))', ST_GEOGPOINT(180,1))",&json!({})).is_err());
}

#[test]
fn nested_geography_and_failed_load_are_atomic() {
    let engine = Engine::open(None).unwrap();
    engine
        .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"positions","type":"GEOGRAPHY","mode":"REPEATED"},{"name":"place","type":"RECORD","fields":[{"name":"point","type":"GEOGRAPHY"}]}]});
    engine
        .create_table(
            "p",
            "d",
            json!({"tableReference":{"tableId":"t"},"schema":schema}),
        )
        .unwrap();
    engine
        .insert(
            "p",
            "d",
            "t",
            &[json!({"positions":["POINT (181 0)"],"place":{"point":"POINT(1 2)"}})],
        )
        .unwrap();
    let config = json!({"writeDisposition":"WRITE_APPEND"});
    assert!(
        engine
            .write_job_rows(
                "p",
                "d",
                "t",
                &schema,
                &[
                    json!({"positions":["POINT (0 0)"]}),
                    json!({"positions":["POINT (0 91)"]})
                ],
                &config
            )
            .is_err()
    );
    assert_eq!(
        engine.read_table("p", "d", "t", 0, 10).unwrap().total_rows,
        1
    );
    let row = &engine
        .query(
            "p",
            "SELECT ST_X(positions[0]) AS x FROM `p.d.t`",
            &json!({}),
        )
        .unwrap()
        .rows[0];
    assert_eq!(row["x"], -179.0);
}

#[test]
fn polygon_parsing_does_not_evaluate_point_cast() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT ST_CONTAINS(ST_GEOGFROMTEXT('POLYGON ((0 0,4 0,4 4,0 4,0 0))'), ST_GEOGPOINT(1,1)) AS inside", &json!({})).unwrap();
    assert_eq!(result.rows[0]["inside"], true);
}

#[test]
fn geography_uses_reserved_schema_without_overwriting_user_macros() {
    let path = std::env::temp_dir().join(format!(
        "bq-geo-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let db = duckdb::Connection::open(&path).unwrap();
        db.execute_batch("CREATE MACRO main.ST_X(x) AS 777")
            .unwrap();
    }
    {
        let engine = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            engine
                .query("p", "SELECT ST_X(ST_GEOGPOINT(1,2)) AS n", &json!({}))
                .unwrap()
                .rows[0]["n"],
            1.0
        );
    }
    {
        let db = duckdb::Connection::open(&path).unwrap();
        let result: i32 = db
            .query_row("SELECT main.ST_X(0)", [], |row| row.get(0))
            .unwrap();
        assert_eq!(result, 777);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn wkt_and_geojson_functions_accept_expression_values() {
    let engine = Engine::open(None).unwrap();
    let row=&engine.query("p","SELECT ST_ASTEXT(ST_GEOGPOINT(1,2)) AS wkt, ST_ASGEOJSON(ST_GEOGPOINT(1,2)) AS geojson",&json!({})).unwrap().rows[0];
    assert_eq!(row["wkt"], "POINT(1 2)");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(row["geojson"].as_str().unwrap()).unwrap()["coordinates"],
        json!([1.0, 2.0])
    );
}

#[test]
fn create_table_geography_preserves_schema() {
    let engine = bq_engine::Engine::open(None).unwrap();
    engine
        .create_dataset(
            "p",
            serde_json::json!({"datasetReference":{"datasetId":"d"}}),
        )
        .unwrap();
    engine
        .query(
            "p",
            "CREATE TABLE d.places (name STRING, point GEOGRAPHY)",
            &serde_json::json!({}),
        )
        .unwrap();
    let table = engine.get_table("p", "d", "places").unwrap();
    assert_eq!(table["schema"]["fields"][1]["type"], "GEOGRAPHY");
    let result = engine
        .query(
            "p",
            "SELECT * FROM d.places ORDER BY name",
            &serde_json::json!({}),
        )
        .unwrap();
    assert_eq!(result.schema["fields"][1]["type"], "GEOGRAPHY");
}
