CREATE OR REPLACE MACRO bq_internal.array_search_ge
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_scaled(a) >= bq_internal.big_scaled(b),
    (a, b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false ELSE bq_internal.orderable(a,b) >= bq_internal.orderable(b,a) END;
CREATE OR REPLACE MACRO bq_internal.array_search_le
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_scaled(a) <= bq_internal.big_scaled(b),
    (a, b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false ELSE bq_internal.orderable(a,b) <= bq_internal.orderable(b,a) END;
