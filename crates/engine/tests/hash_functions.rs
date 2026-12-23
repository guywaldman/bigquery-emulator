use bq_engine::Engine;
use serde_json::json;

#[test]
fn digest_strings_bytes_and_nulls() {
    let engine = Engine::open(None).unwrap();
    let result = engine.query("p", "SELECT MD5('Hello World') AS m, SHA1('Hello World') AS s, TO_HEX(SHA256('Hello World')) AS h, TO_HEX(SHA512(CAST('Hello World' AS BYTES))) AS h512, SHA1(NULL) AS n", &json!({})).unwrap();
    assert_eq!(result.schema["fields"][0]["type"], "BYTES");
    assert_eq!(result.schema["fields"][1]["type"], "BYTES");
    assert_eq!(result.rows[0]["m"], "sQqNsWTgdUEFt6mb5y4/5Q==");
    assert_eq!(result.rows[0]["s"], "Ck1VqNd45QIvq3AZd8XYQLvEhtA=");
    assert_eq!(
        result.rows[0]["h"],
        "a591a6d40bf420404a011733cfb7b190d62c65bf0bcda32b57b277d9ad9f146e"
    );
    assert_eq!(
        result.rows[0]["h512"],
        "2c74fd17edafd80e8447b0d46741ee243b7eb74dd2149a0ab1b9246fb30382f27e853d8585719e0e67cbda0daa8f51671064615d645ae27acb15bfb1447f459b"
    );
    assert!(result.rows[0]["n"].is_null());
}

#[test]
fn fingerprint_matches_bigquery_examples_and_survives_restart() {
    let path = std::env::temp_dir().join(format!("bq-hash-{}.duckdb", std::process::id()));
    let _ = std::fs::remove_file(&path);
    for _ in 0..2 {
        let engine = Engine::open(Some(&path)).unwrap();
        let result = engine.query("p", "SELECT FARM_FINGERPRINT('1footrue') AS a, FARM_FINGERPRINT('2applefalse') AS b, FARM_FINGERPRINT('3true') AS c, FARM_FINGERPRINT(CAST('1footrue' AS BYTES)) AS d, FARM_FINGERPRINT(NULL) AS n", &json!({})).unwrap();
        assert_eq!(result.rows[0]["a"], json!(-1541654101129638711_i64));
        assert_eq!(result.rows[0]["b"], json!(2794438866806483259_i64));
        assert_eq!(result.rows[0]["c"], json!(-4880158226897771312_i64));
        assert_eq!(result.rows[0]["d"], result.rows[0]["a"]);
        assert!(result.rows[0]["n"].is_null());
    }
    std::fs::remove_file(path).unwrap();
}
