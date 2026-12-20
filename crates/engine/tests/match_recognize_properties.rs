use serde_json::{Value, json};
#[test]
fn exhaustive_small_partitions() {
    let e = bq_engine::Engine::open(None).unwrap();
    let mut structs = Vec::new();
    for id in 0..81 {
        let mut n = id;
        for i in 0..4 {
            let v = n % 3;
            n /= 3;
            structs.push(format!("STRUCT({id} AS id, {i} AS i, {v} AS v)"));
        }
    }
    let source = format!("WITH t AS (SELECT * FROM UNNEST([{}]))", structs.join(","));
    for (pattern, overlap) in [
        ("a* b*", false),
        ("a* b*", true),
        ("a*? b*", false),
        ("a+? b+?", false),
        ("a+? b+?", true),
    ] {
        let skip = if overlap {
            "AFTER MATCH SKIP TO NEXT ROW"
        } else {
            ""
        };
        let sql = format!(
            "{source} SELECT * FROM t MATCH_RECOGNIZE(PARTITION BY id ORDER BY i MEASURES MATCH_NUMBER() AS m, COUNT(*) AS n, MIN(i) AS lo, MAX(i) AS hi {skip} PATTERN ({pattern}) DEFINE a AS v=1,b AS v=2) ORDER BY id,m"
        );
        let actual = e.query("p", &sql, &json!({})).unwrap().rows;
        let mut expected: Vec<Value> = Vec::new();
        for id in 0..81 {
            let mut n = id;
            let mut vals = Vec::new();
            for _ in 0..4 {
                vals.push(n % 3);
                n /= 3;
            }
            let mut s = 0;
            let mut m = 0;
            while s < 4 {
                let mut a = s;
                if pattern != "a*? b*" {
                    while a < 4 && vals[a] == 1 {
                        a += 1;
                    }
                }
                let mut end = a;
                if pattern == "a+? b+?" {
                    if a == s || a == 4 || vals[a] != 2 {
                        s += 1;
                        continue;
                    }
                    end += 1;
                } else {
                    while end < 4 && vals[end] == 2 {
                        end += 1;
                    }
                }
                m += 1;
                expected.push(json!({"id":id,"m":m,"n":end-s,"lo":if end>s{Some(s)}else{None},"hi":if end>s{Some(end-1)}else{None}}));
                s = if overlap { s + 1 } else { end.max(s + 1) };
            }
        }
        assert_eq!(actual, expected, "{pattern}, overlap={overlap}");
    }
}
