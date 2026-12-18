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
}
