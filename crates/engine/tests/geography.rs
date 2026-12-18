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
    let typed = engine
        .query("p", "SELECT TYPEOF(g) AS typ, g FROM `p.d.t`", &json!({}))
        .unwrap();
    assert_eq!(
        typed.rows,
        vec![json!({"typ":"GEOGRAPHY","g":"POINT(1 0)"})]
    );
    assert_eq!(typed.schema["fields"][1]["type"], "GEOGRAPHY");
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

#[test]
fn geography_shape_properties_and_binary_roundtrip() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ST_ISEMPTY(ST_GEOGFROMTEXT('POINT EMPTY')) AS empty, ST_DIMENSION(ST_GEOGFROMTEXT('POINT EMPTY')) AS d0, ST_DIMENSION(ST_GEOGPOINT(0,0)) AS d1, ST_NUMPOINTS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 1,2 2)')) AS n, ST_NUMPOINTS(ST_GEOGFROMTEXT('POLYGON((0 0,1 0,1 1,0 0))')) AS np, ST_NUMGEOMETRIES(ST_GEOGFROMTEXT('MULTIPOINT(0 0,1 1)')) AS ng, ST_ASTEXT(ST_GEOGFROMWKB(ST_ASWKB(ST_GEOGPOINT(1,2)))) AS w, ST_ASTEXT(ST_GEOGFROMTEXT('POINT EMPTY')) AS ew";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"empty":true,"d0":-1,"d1":0,"n":3,"np":4,"ng":2,"w":"POINT(1 2)","ew":"GEOMETRYCOLLECTION EMPTY"})
        ]
    );
}

#[test]
fn typed_null_geography_propagates() {
    let e = Engine::open(None).unwrap();
    let r=e.query("p","SELECT TYPEOF(CAST(NULL AS GEOGRAPHY)) AS t, ST_DISTANCE(CAST(NULL AS GEOGRAPHY), ST_GEOGPOINT(0,0)) AS d", &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"t":"GEOGRAPHY","d":null})]);
    assert_eq!(r.schema["fields"][1]["type"], "FLOAT");
}

#[test]
fn geography_collection_counts_and_dimension() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ST_DIMENSION(ST_GEOGFROMTEXT('GEOMETRYCOLLECTION(POINT(10 10),LINESTRING(4 0,5 1),POLYGON((0 0,2 0,2 2,0 0)))')) d, ST_NUMPOINTS(ST_GEOGFROMTEXT('GEOMETRYCOLLECTION(POINT(10 10),LINESTRING(4 0,5 1),POLYGON((0 0,2 0,2 2,0 0)))')) n, ST_NUMGEOMETRIES(ST_GEOGFROMTEXT('GEOMETRYCOLLECTION(POINT(10 10),LINESTRING(4 0,5 1),POLYGON((0 0,2 0,2 2,0 0)))')) g, ST_ISEMPTY(CAST(NULL AS GEOGRAPHY)) nil";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"d":2,"n":7,"g":3,"nil":null})]
    );
}

#[test]
fn spherical_length_and_area() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ST_LENGTH(ST_GEOGFROMTEXT('LINESTRING(0 0,90 0)')) AS l, ST_LENGTH(ST_GEOGPOINT(0,0)) AS point_length, ST_AREA(ST_GEOGFROMTEXT('POLYGON((0 0,90 0,0 90,0 0))')) AS a, ST_AREA(ST_GEOGPOINT(0,0)) AS point_area, ST_LENGTH(CAST(NULL AS GEOGRAPHY)) AS nil";
    let r = e.query("p", sql, &json!({})).unwrap();
    let row = &r.rows[0];
    let radius = 6_371_008.8_f64;
    assert!((row["l"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2 * radius).abs() < 0.01);
    assert!(
        (row["a"].as_f64().unwrap() - std::f64::consts::FRAC_PI_2 * radius * radius).abs() < 1.0
    );
    assert_eq!(row["point_length"], 0.0);
    assert_eq!(row["point_area"], 0.0);
    assert!(row["nil"].is_null());
    assert!(
        e.query("p", "SELECT ST_AREA(ST_GEOGPOINT(0,0), TRUE)", &json!({}))
            .is_err()
    );
}

#[test]
fn geography_point_topology_and_polygon_boundary() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT ST_EQUALS(ST_GEOGPOINT(1,2),ST_GEOGPOINT(1,2)) AS e, ST_DISJOINT(ST_GEOGPOINT(1,2),ST_GEOGPOINT(2,2)) AS dj, ST_COVERS(ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))'),ST_GEOGPOINT(0,1)) AS cv, ST_WITHIN(ST_GEOGPOINT(1,1),ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))')) AS wi, ST_CONTAINS(ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))'),ST_GEOGPOINT(0,1)) AS cb";
    assert_eq!(
        e.query("p", sql, &json!({})).unwrap().rows,
        vec![json!({"e":true,"dj":true,"cv":true,"wi":true,"cb":false})]
    );
}

#[test]
fn geography_point_set_operations() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ST_ASTEXT(ST_UNION(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,1))) u, ST_ASTEXT(ST_INTERSECTION(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,1))) i, ST_ASTEXT(ST_DIFFERENCE(ST_GEOGPOINT(0,0),ST_GEOGPOINT(1,1))) d, ST_ASTEXT(ST_CENTROID(ST_GEOGPOINT(1,2))) c";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["i"], "GEOMETRYCOLLECTION EMPTY");
    assert_eq!(r.rows[0]["d"], "POINT(0 0)");
    assert_eq!(r.rows[0]["c"], "POINT(1 2)");
    assert_eq!(r.rows[0]["u"], "MULTIPOINT(0 0, 1 1)");
    let q = "SELECT ST_X(ST_INTERSECTION(ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))'),ST_GEOGPOINT(1,1))) x";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"x":1.0})]
    );
}

#[test]
fn geography_point_operations_on_rows() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT x, ST_ASTEXT(ST_UNION(ST_GEOGPOINT(x,0),ST_GEOGPOINT(x+1,0))) AS u, ST_ASTEXT(ST_DIFFERENCE(ST_GEOGPOINT(x,0),ST_GEOGPOINT(0,0))) AS d FROM UNNEST([0,1]) x ORDER BY x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"x":0,"u":"MULTIPOINT(0 0, 1 0)","d":"GEOMETRYCOLLECTION EMPTY"}),
            json!({"x":1,"u":"MULTIPOINT(1 0, 2 0)","d":"POINT(1 0)"})
        ]
    );
}

#[test]
fn geography_point_operations_propagate_null_and_empty() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ST_ASTEXT(ST_UNION(CAST(NULL AS GEOGRAPHY),ST_GEOGPOINT(0,0))) n, ST_ASTEXT(ST_UNION(ST_GEOGFROMTEXT('POINT EMPTY'),ST_GEOGPOINT(1,2))) u, ST_ASTEXT(ST_INTERSECTION(ST_GEOGFROMTEXT('POINT EMPTY'),ST_GEOGPOINT(1,2))) i, ST_ASTEXT(ST_CENTROID(ST_GEOGFROMTEXT('POINT EMPTY'))) c";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![
            json!({"n":null,"u":"POINT(1 2)","i":"GEOMETRYCOLLECTION EMPTY","c":"GEOMETRYCOLLECTION EMPTY"})
        ]
    );
}

#[test]
fn geography_type_survives_expressions_and_multiple_result_chunks() {
    let e = Engine::open(None).unwrap();
    let q = "WITH p AS (SELECT ST_GEOGPOINT(1,2) AS g) SELECT TYPEOF(g) AS typ, g, IF(TRUE,g,CAST(NULL AS GEOGRAPHY)) AS h FROM p";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"typ":"GEOGRAPHY","g":"POINT(1 2)","h":"POINT(1 2)"})]
    );
    assert_eq!(r.schema["fields"][1]["type"], "GEOGRAPHY");
    assert_eq!(r.schema["fields"][2]["type"], "GEOGRAPHY");
    let q = "SELECT x, IF(MOD(x,2)=0,ST_GEOGPOINT(x,0),CAST(NULL AS GEOGRAPHY)) AS g FROM UNNEST(GENERATE_ARRAY(0,6000)) x ORDER BY x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows.len(), 6001);
    assert_eq!(r.rows[0]["g"], "POINT(0 0)");
    assert!(r.rows[1]["g"].is_null());
    assert_eq!(r.rows[6000]["g"], "POINT(-120 0)");
    for (i, row) in r.rows.iter().enumerate() {
        assert_eq!(row["x"], i);
        if i % 2 == 0 {
            let lon = if i == 180 {
                180
            } else {
                (i as i64 + 180).rem_euclid(360) - 180
            };
            assert_eq!(row["g"], format!("POINT({lon} 0)"));
        } else {
            assert!(row["g"].is_null());
        }
    }
    assert_eq!(r.schema["fields"][1]["type"], "GEOGRAPHY");
}

#[test]
fn geography_array_values_keep_schema_and_nulls() {
    let e = Engine::open(None).unwrap();
    let r = e
        .query(
            "p",
            "SELECT [ST_GEOGPOINT(1,2), CAST(NULL AS GEOGRAPHY)] AS g",
            &json!({}),
        )
        .unwrap();
    assert_eq!(r.rows, vec![json!({"g":["POINT(1 2)",null]})]);
    assert_eq!(r.schema["fields"][0]["type"], "GEOGRAPHY");
    assert_eq!(r.schema["fields"][0]["mode"], "REPEATED");
}

#[test]
fn legacy_varchar_geography_table_remains_readable() {
    let path = std::env::temp_dir().join(format!("bq-legacy-geography-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    {
        let e = Engine::open(Some(&path)).unwrap();
        e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        e.create_table("p","d",json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"g","type":"GEOGRAPHY"}]}})).unwrap();
        e.insert("p", "d", "t", &[json!({"g":"POINT(1 2)"})])
            .unwrap();
    }
    {
        let db = duckdb::Connection::open(&path).unwrap();
        db.execute_batch(&format!(
            "ALTER TABLE {} ALTER COLUMN g TYPE VARCHAR",
            googlesql::tbl("p", "d", "t")
        ))
        .unwrap();
    }
    {
        let e = Engine::open(Some(&path)).unwrap();
        assert_eq!(
            e.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["type"],
            "GEOGRAPHY"
        );
        let r = e.query("p", "SELECT * FROM `p.d.t`", &json!({})).unwrap();
        assert_eq!(r.rows, vec![json!({"g":"POINT (1 2)"})]);
        assert_eq!(r.schema["fields"][0]["type"], "GEOGRAPHY");
        e.insert("p", "d", "t", &[json!({"g":"POINT(3 4)"})])
            .unwrap();
        assert_eq!(e.read_table("p", "d", "t", 0, 10).unwrap().total_rows, 2);
        assert_eq!(
            e.query(
                "p",
                "SELECT ST_X(g) x FROM `p.d.t` WHERE ST_X(g) = 1",
                &json!({})
            )
            .unwrap()
            .rows,
            vec![json!({"x":1.0})]
        );
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn geography_cast_identity_and_safe_null() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT CAST(ST_GEOGPOINT(1,2) AS GEOGRAPHY) AS g, SAFE_CAST(NULL AS GEOGRAPHY) AS n";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows, vec![json!({"g":"POINT(1 2)","n":null})]);
    assert!(
        r.schema["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["type"] == "GEOGRAPHY")
    );
}

#[test]
fn geography_json_casts_preserve_other_field_values() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT CAST(ST_GEOGPOINT(1,2) AS JSON) a, SAFE_CAST(ST_GEOGPOINT(1,2) AS JSON) b, CAST([ST_GEOGPOINT(1,2)] AS JSON) c, CAST(STRUCT(ST_GEOGPOINT(1,2) AS geo, 'POINT (unchanged)' AS text, NUMERIC '12345678901234567890123456789.123456789' AS n) AS JSON) d, TO_JSON_STRING(STRUCT(ST_GEOGPOINT(1,2) AS geo, b'\\x00\\xff' AS bytes)) e, CAST(b'\\x00\\xff' AS JSON) f";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["a"], "\"POINT(1 2)\"");
    assert_eq!(r.rows[0]["b"], "\"POINT(1 2)\"");
    assert_eq!(r.rows[0]["c"], "[\"POINT(1 2)\"]");
    let d = r.rows[0]["d"].as_str().unwrap();
    assert!(d.contains("POINT(1 2)"));
    assert!(d.contains("POINT (unchanged)"));
    assert!(d.contains("12345678901234567890123456789.123456789"));
    assert_eq!(
        r.rows[0]["e"],
        "{\"geo\":\"POINT(1 2)\",\"bytes\":\"AP8=\"}"
    );
    assert_eq!(r.rows[0]["f"], "\"\\\\x00\\\\xFF\"");
}

#[test]
fn geography_json_rewrite_preserves_negative_zero_and_nested_json_type() {
    let e = Engine::open(None).unwrap();
    let config = json!({"parameterMode":"NAMED","queryParameters":[{"name":"v","parameterType":{"type":"FLOAT64"},"parameterValue":{"value":"-0.0"}}]});
    let r = e
        .query(
            "p",
            "SELECT CAST(@v AS JSON) AS j, TO_JSON(TO_JSON(ST_GEOGPOINT(1,2))) AS nested",
            &config,
        )
        .unwrap();
    assert_eq!(r.rows[0]["j"], "-0.0");
    assert_eq!(r.rows[0]["nested"], "\"POINT(1 2)\"");
    assert_eq!(r.schema["fields"][0]["type"], "JSON");
    assert_eq!(r.schema["fields"][1]["type"], "JSON");
}

#[test]
fn geography_json_null_and_nested_collection() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT CAST(CAST(NULL AS GEOGRAPHY) AS JSON) a, TO_JSON(CAST(NULL AS GEOGRAPHY)) b, TO_JSON_STRING(CAST(NULL AS GEOGRAPHY)) c, TO_JSON_STRING(STRUCT(ST_GEOGFROMTEXT('GEOMETRYCOLLECTION(POINT(10 10),LINESTRING(4 0,5 1))') AS g, 'POINT (unchanged)' AS s)) d";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert!(r.rows[0]["a"].is_null());
    assert_eq!(r.rows[0]["b"], "null");
    assert_eq!(r.rows[0]["c"], "null");
    assert_eq!(
        r.rows[0]["d"],
        "{\"g\":\"GEOMETRYCOLLECTION(POINT(10 10), LINESTRING(4 0, 5 1))\",\"s\":\"POINT (unchanged)\"}"
    );
}

#[test]
fn geography_point_aggregates_keep_duplicates_for_centroid() {
    let e = Engine::open(None).unwrap();
    let q = "WITH t AS (SELECT ST_GEOGPOINT(1,5) g UNION ALL SELECT ST_GEOGPOINT(1,2) UNION ALL SELECT ST_GEOGPOINT(1,-1) UNION ALL SELECT ST_GEOGPOINT(1,-1) UNION ALL SELECT CAST(NULL AS GEOGRAPHY)) SELECT ST_ASTEXT(ST_UNION_AGG(g)) u, ST_Y(ST_CENTROID_AGG(g)) y, TYPEOF(ST_CENTROID_AGG(g)) typ FROM t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["u"], "MULTIPOINT(1 -1, 1 2, 1 5)");
    assert!((r.rows[0]["y"].as_f64().unwrap() - 1.24961422620969).abs() < 1e-10);
    assert_eq!(r.rows[0]["typ"], "GEOGRAPHY");
    assert!(
        e.query(
            "p",
            "SELECT ST_UNION_AGG(ST_GEOGFROMTEXT('LINESTRING(0 0,1 1)'))",
            &json!({})
        )
        .is_err()
    );
}

#[test]
fn geography_point_aggregates_handle_groups_empty_and_dateline() {
    let e = Engine::open(None).unwrap();
    let q = "SELECT ST_ASTEXT(ST_UNION_AGG(g)) u, ST_X(ST_CENTROID_AGG(g)) x, ST_Y(ST_CENTROID_AGG(g)) y FROM UNNEST([ST_GEOGPOINT(179,0),ST_GEOGPOINT(-179,0),CAST(NULL AS GEOGRAPHY)]) g";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["u"], "MULTIPOINT(-179 0, 179 0)");
    assert!((r.rows[0]["x"].as_f64().unwrap().abs() - 180.0).abs() < 1e-9);
    assert_eq!(r.rows[0]["y"], 0.0);
    let q = "WITH t AS (SELECT CAST(NULL AS GEOGRAPHY) g) SELECT ST_UNION_AGG(g) u, ST_CENTROID_AGG(g) c FROM t";
    let r = e.query("p", q, &json!({})).unwrap();
    assert!(r.rows[0]["u"].is_null());
    assert!(r.rows[0]["c"].is_null());
    assert_eq!(r.schema["fields"][0]["type"], "GEOGRAPHY");
}

#[test]
fn geography_composed_topology_and_symmetric_centroid() {
    let e = Engine::open(None).unwrap();
    let sql = "WITH q AS (SELECT ST_GEOGFROMTEXT('POLYGON((0 0,4 0,4 4,0 4,0 0))') p, ST_GEOGPOINT(0,1) edge, ST_GEOGPOINT(8,8) outside) SELECT ST_EQUALS(ST_INTERSECTION(p,edge),edge) eq, ST_COVERS(p,edge) covers, ST_INTERSECTS(p,edge) intersects, ST_INTERSECTS(p,outside) disjoint FROM q";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert_eq!(
        r.rows,
        vec![json!({"eq":true,"covers":true,"intersects":true,"disjoint":false})]
    );
    assert_eq!(r.schema["fields"][0]["type"], "BOOLEAN");
    let sql = "SELECT ST_DISTANCE(ST_CENTROID_AGG(g),ST_GEOGPOINT(180,0)) d, TYPEOF(ST_CENTROID_AGG(g)) typ FROM UNNEST([ST_GEOGPOINT(179,0),ST_GEOGPOINT(-179,0)]) g";
    let r = e.query("p", sql, &json!({})).unwrap();
    assert!(r.rows[0]["d"].as_f64().unwrap() < 0.01);
    assert_eq!(r.rows[0]["typ"], "GEOGRAPHY");
}

#[test]
fn line_topology_and_symmetric_centroid() {
    let e = Engine::open(None).unwrap();
    for q in [
        "SELECT IF(ST_EQUALS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGFROMTEXT(\"LINESTRING(1 0,0 0)\")),1,0) v",
        "SELECT IF(ST_COVERS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_INTERSECTS(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_EQUALS(ST_INTERSECTION(ST_GEOGFROMTEXT(\"LINESTRING(0 0,1 0)\"),ST_GEOGPOINT(0,0)),ST_GEOGPOINT(0,0)),1,0) v",
        "SELECT IF(ST_EQUALS(ST_CENTROID_AGG(ST_GEOGPOINT(x,0)),ST_GEOGPOINT(1,0)),1,0) v FROM UNNEST([0,2]) x",
    ] {
        let r = e
            .query("p", q, &json!({}))
            .unwrap_or_else(|e| panic!("{q}: {e:?}"));
        assert_eq!(r.rows, vec![json!({"v":1})], "{q}");
        assert_eq!(r.schema["fields"][0]["type"], "INTEGER");
    }
    let q = "SELECT ST_EQUALS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 0)'),ST_GEOGFROMTEXT('LINESTRING(0 0,0.5 0,1 0)')) subdivided, ST_EQUALS(ST_GEOGFROMTEXT('LINESTRING(0 0,0.5 0,1 0)'),ST_GEOGFROMTEXT('LINESTRING(0 0,0.5 0.1,1 0)')) different, ST_COVERS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 0)'),ST_GEOGPOINT(0.5,0)) middle, ST_INTERSECTS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 0)'),ST_GEOGPOINT(0.5,0.000001)) nearby, ST_CONTAINS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 0)'),ST_GEOGPOINT(0,0)) endpoint, ST_CONTAINS(ST_GEOGFROMTEXT('LINESTRING(0 0,1 0)'),ST_GEOGPOINT(0.5,0)) interior, ST_EQUALS(ST_GEOGPOINT(1,0),ST_GEOGPOINT(1.000000000001,0)) unequal";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![
            json!({"subdivided":true,"different":false,"middle":true,"nearby":false,"endpoint":false,"interior":true,"unequal":false})
        ]
    );
    let q = "SELECT ST_X(ST_CENTROID_AGG(ST_GEOGPOINT(x,0))) x, ST_Y(ST_CENTROID_AGG(ST_GEOGPOINT(x,0))) y, ST_DISTANCE(ST_CENTROID_AGG(ST_GEOGPOINT(x,0)),ST_GEOGPOINT(1,0)) d FROM UNNEST([0,2]) x";
    let r = e.query("p", q, &json!({})).unwrap();
    assert_eq!(r.rows[0]["x"], 1.0);
    assert_eq!(r.rows[0]["y"], 0.0);
    assert!(r.rows[0]["d"].as_f64().unwrap() < 1e-8);
    let q = "SELECT ST_X(ST_CENTROID_AGG(ST_GEOGPOINT(x,10))) lon, ST_Y(ST_CENTROID_AGG(ST_GEOGPOINT(x,10))) lat FROM UNNEST([0,2]) x";
    let forward = e.query("p", q, &json!({})).unwrap();
    let reverse = e
        .query("p", &q.replace("[0,2]", "[2,0]"), &json!({}))
        .unwrap();
    assert_eq!(forward.rows, reverse.rows);
    assert_eq!(forward.rows[0]["lon"], 1.0);
    let q = "SELECT ST_COVERS(ST_GEOGFROMTEXT('LINESTRING(179 0,-179 0)'),ST_GEOGPOINT(180,0)) v";
    assert_eq!(
        e.query("p", q, &json!({})).unwrap().rows,
        vec![json!({"v":true})]
    );
}
