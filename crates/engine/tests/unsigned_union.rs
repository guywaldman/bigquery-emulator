use arrow_array::{Array, UInt64Array};
use arrow_schema::DataType;
use bq_engine::Engine;
use serde_json::json;

#[test]
fn unsigned_union_keeps_unsigned_type_for_nonnegative_literals() {
    let e = Engine::open(None).unwrap();
    let sql = "SELECT x FROM (SELECT CAST(NULL AS UINT64) AS x UNION ALL SELECT 3 UNION ALL SELECT 18446744073709551615) ORDER BY x";
    let mut values = Vec::new();
    e.stream("p", sql, &json!({}), |batch| {
        assert_eq!(batch.schema().field(0).data_type(), &DataType::UInt64);
        let column = batch
            .column(0)
            .as_any()
            .downcast_ref::<UInt64Array>()
            .unwrap();
        for i in 0..column.len() {
            values.push((!column.is_null(i)).then(|| column.value(i)));
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(values, [None, Some(3), Some(u64::MAX)]);
}
