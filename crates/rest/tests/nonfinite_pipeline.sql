WITH source_data AS (
 SELECT CASE MOD(id,10)
 WHEN 0 THEN CAST(NULL AS FLOAT64)
 WHEN 1 THEN IEEE_DIVIDE(0,0)
 WHEN 2 THEN IEEE_DIVIDE(1,0)
 WHEN 3 THEN IEEE_DIVIDE(-1,0)
 ELSE CAST(MOD(id,10) AS FLOAT64)
 END v
 FROM UNNEST(GENERATE_ARRAY(0,9999)) id
), classified AS (
 SELECT *,
 CASE WHEN v IS NULL THEN "null"
 WHEN IS_NAN(v) THEN "nan"
 WHEN IS_INF(v) AND v>0 THEN "positive_inf"
 WHEN IS_INF(v) THEN "negative_inf"
 ELSE "finite" END category
 FROM source_data
), normalized AS (
 SELECT *,IF(category="finite",v,NULL) finite_value
 FROM classified
), summary AS (
 SELECT
 COUNT(*) records,
 COUNT(v) nonnull_records,
 COUNTIF(category="nan") nan_records,
 SUM(finite_value) finite_sum,
 IS_NAN(SUM(v)) raw_sum_nan,
 IS_NAN(MIN(v)) raw_min_nan,
 IS_NAN(MAX(v)) raw_max_nan
 FROM normalized
)
SELECT TO_JSON_STRING(STRUCT(
 records AS records,
 nonnull_records AS nonnull_records,
 nan_records AS nan_records,
 CAST(finite_sum AS INT64) AS finite_sum,
 raw_sum_nan AS raw_sum_nan,
 raw_min_nan AS raw_min_nan,
 raw_max_nan AS raw_max_nan
)) FROM summary
