#![cfg(feature = "collation")]

use bq_engine::Engine;
use serde_json::json;
#[test]
fn split_uses_collation_matches() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT SPLIT(COLLATE('defAbCdef','und:ci'),'abc') AS s",
            json!(["def", "def"]),
        ),
        (
            "SELECT SPLIT(COLLATE('defA۝bCdef','und:ci'),'abc') AS s",
            json!(["def", "def"]),
        ),
        (
            "SELECT SPLIT(COLLATE('a,b','binary')) AS s",
            json!(["a", "b"]),
        ),
        (
            "SELECT SPLIT(COLLATE('αβ','und:ci'),'') AS s",
            json!(["α", "β"]),
        ),
    ] {
        let result = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(result.rows[0]["s"], expected, "{sql}");
    }
}

#[test]
fn instr_uses_collation_and_overlapping_positions() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        ("SELECT INSTR(COLLATE('..abc,.,','und:ci'),'ABC') AS n", 3),
        (
            "SELECT INSTR(COLLATE('..abc,,.aBc,','und:ci'),'ABC',2,2) AS n",
            9,
        ),
        (
            "SELECT INSTR(COLLATE('..abc,,.aBc,','und:ci'),'ABC',-1,2) AS n",
            3,
        ),
        ("SELECT INSTR(COLLATE('αAaA','und:ci'),'aa',1,2) AS n", 3),
        ("SELECT INSTR(COLLATE('αAaA','binary'),'a',-1,1) AS n", 3),
    ] {
        let r = e
            .query("p", sql, &json!({}))
            .unwrap_or_else(|err| panic!("{sql}: {err}"));
        assert_eq!(r.rows[0]["n"], expected, "{sql}");
    }
}
