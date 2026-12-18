CREATE OR REPLACE MACRO bq_internal.big_abs
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(CASE WHEN bq_internal.big_scaled(n) < 0 THEN -bq_internal.big_scaled(n) ELSE bq_internal.big_scaled(n) END),
    (n) AS main.abs(n);
CREATE OR REPLACE MACRO bq_internal.big_sign
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(CASE WHEN bq_internal.big_scaled(n) IS NULL THEN NULL WHEN bq_internal.big_scaled(n) < 0 THEN bq_internal.big_scaled(-1) WHEN bq_internal.big_scaled(n) > 0 THEN bq_internal.big_scaled(1) ELSE bq_internal.big_scaled(0) END),
    (n) AS main.sign(n);
CREATE OR REPLACE MACRO bq_internal.round_big(n STRUCT(__bq_bignumeric VARCHAR), places, mode) AS
    bq_internal.big_result(bq_big_round(bq_big_scaled(n.__bq_bignumeric), CAST(places AS BIGINT), mode));
CREATE OR REPLACE MACRO bq_internal.big_round
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'ROUND_HALF_AWAY_FROM_ZERO'),
    (n) AS main.round(n),
    (n STRUCT(__bq_bignumeric VARCHAR), places) AS bq_internal.round_big(n, places, 'ROUND_HALF_AWAY_FROM_ZERO'),
    (n, places) AS main.round(n, places),
    (n STRUCT(__bq_bignumeric VARCHAR), places, mode) AS bq_internal.round_big(n, places, mode);
CREATE OR REPLACE MACRO bq_internal.big_trunc
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'TRUNC'),
    (n) AS main.trunc(n),
    (n STRUCT(__bq_bignumeric VARCHAR), places) AS bq_internal.round_big(n, places, 'TRUNC'),
    (n, places) AS main.trunc(n, places);
CREATE OR REPLACE MACRO bq_internal.big_floor
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'FLOOR'),
    (n) AS main.floor(n);
CREATE OR REPLACE MACRO bq_internal.big_ceil
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'CEIL'),
    (n) AS main.ceil(n);
CREATE OR REPLACE MACRO bq_internal.big_ceiling
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'CEIL'),
    (n) AS main.ceiling(n);
CREATE OR REPLACE MACRO bq_internal.big_sum
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.sum(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.sum(n);
CREATE OR REPLACE MACRO bq_internal.big_min
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.min(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.min(n);
CREATE OR REPLACE MACRO bq_internal.big_max
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.max(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.max(n);
CREATE OR REPLACE MACRO bq_internal.big_avg
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(bq_big_average(CAST(main.sum(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), CAST(main.count(n) AS BIGINT))),
    (n) AS main.avg(n);
CREATE OR REPLACE MACRO bq_internal.big_sum_distinct
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.sum(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.sum(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.big_min_distinct
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.min(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.min(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.big_max_distinct
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.max(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.max(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.big_avg_distinct
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(bq_big_average(CAST(main.sum(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), CAST(main.count(DISTINCT n) AS BIGINT))),
    (n) AS main.avg(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.rand() AS main.random();
CREATE OR REPLACE MACRO bq_internal.generate_uuid() AS CAST(main.uuid() AS VARCHAR);

CREATE OR REPLACE MACRO bq_internal.range_bucket(point, boundaries) AS
    list_extract(list_transform([point], lambda p:
        CASE
            WHEN p IS NULL OR boundaries IS NULL OR
                (typeof(p) IN ('FLOAT', 'DOUBLE') AND isnan(try_cast(p AS DOUBLE))) THEN NULL
            WHEN list_position(boundaries, NULL) IS NOT NULL OR
                (typeof(boundaries) IN ('FLOAT[]', 'DOUBLE[]') AND
                 isnan(try_cast(list_max(boundaries) AS DOUBLE))) OR
                boundaries <> list_sort(boundaries)
                THEN error('Invalid RANGE_BUCKET boundaries')
            ELSE list_count(list_filter(boundaries, lambda b: b <= p))
        END), 1);
