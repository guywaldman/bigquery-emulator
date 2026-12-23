CREATE OR REPLACE MACRO bq_internal.big_abs
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(CASE WHEN bq_internal.big_scaled(n) < 0 THEN -bq_internal.big_scaled(n) ELSE bq_internal.big_scaled(n) END),
    (n) AS main.abs(n);
CREATE OR REPLACE MACRO bq_internal.cast_int64(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN
        CASE WHEN v IS NULL THEN NULL
        WHEN regexp_matches(trim(CAST(v AS VARCHAR)), '^[+-]?0[xX]') THEN
            CAST(CASE WHEN starts_with(trim(CAST(v AS VARCHAR)), '-') THEN -CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                      WHEN starts_with(trim(CAST(v AS VARCHAR)), '+') THEN CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                      ELSE CAST(trim(CAST(v AS VARCHAR)) AS HUGEINT) END AS BIGINT)
        WHEN regexp_full_match(trim(CAST(v AS VARCHAR)), '[+-]?[0-9]+') THEN CAST(v AS BIGINT)
        ELSE CAST('invalid INT64 value' AS BIGINT) END
    WHEN typeof(v) IN ('FLOAT', 'DOUBLE') THEN CAST(round(TRY_CAST(v AS DOUBLE)) AS BIGINT)
    WHEN typeof(v) = 'STRUCT(__bq_bignumeric VARCHAR)' THEN CAST((TRY_CAST(v AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric AS BIGINT)
    ELSE CAST(v AS BIGINT) END), 1);
CREATE OR REPLACE MACRO bq_internal.safe_cast_int64(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN
        CASE WHEN v IS NULL THEN NULL
        WHEN regexp_matches(trim(CAST(v AS VARCHAR)), '^[+-]?0[xX]') THEN
            TRY_CAST(CASE WHEN starts_with(trim(CAST(v AS VARCHAR)), '-') THEN -TRY_CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                          WHEN starts_with(trim(CAST(v AS VARCHAR)), '+') THEN TRY_CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                          ELSE TRY_CAST(trim(CAST(v AS VARCHAR)) AS HUGEINT) END AS BIGINT)
        WHEN regexp_full_match(trim(CAST(v AS VARCHAR)), '[+-]?[0-9]+') THEN TRY_CAST(v AS BIGINT)
        ELSE NULL END
    WHEN typeof(v) IN ('FLOAT', 'DOUBLE') THEN TRY_CAST(round(TRY_CAST(v AS DOUBLE)) AS BIGINT)
    WHEN typeof(v) = 'STRUCT(__bq_bignumeric VARCHAR)' THEN TRY_CAST((TRY_CAST(v AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric AS BIGINT)
    ELSE TRY_CAST(v AS BIGINT) END), 1);
CREATE OR REPLACE MACRO bq_internal.cast_wide_integer(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN
        CASE WHEN v IS NULL THEN NULL
        WHEN regexp_matches(trim(CAST(v AS VARCHAR)), '^[+-]?0[xX]') THEN
            CASE WHEN starts_with(trim(CAST(v AS VARCHAR)), '-') THEN -CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                 WHEN starts_with(trim(CAST(v AS VARCHAR)), '+') THEN CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                 ELSE CAST(trim(CAST(v AS VARCHAR)) AS HUGEINT) END
        WHEN regexp_full_match(trim(CAST(v AS VARCHAR)), '[+-]?[0-9]+') THEN CAST(v AS HUGEINT)
        ELSE CAST('invalid integer value' AS HUGEINT) END
    WHEN typeof(v) IN ('FLOAT', 'DOUBLE') THEN CAST(round(TRY_CAST(v AS DOUBLE)) AS HUGEINT)
    WHEN typeof(v) = 'STRUCT(__bq_bignumeric VARCHAR)' THEN CAST((TRY_CAST(v AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric AS HUGEINT)
    ELSE CAST(v AS HUGEINT) END), 1);
CREATE OR REPLACE MACRO bq_internal.safe_cast_wide_integer(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN
        CASE WHEN v IS NULL THEN NULL
        WHEN regexp_matches(trim(CAST(v AS VARCHAR)), '^[+-]?0[xX]') THEN
            CASE WHEN starts_with(trim(CAST(v AS VARCHAR)), '-') THEN -TRY_CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                 WHEN starts_with(trim(CAST(v AS VARCHAR)), '+') THEN TRY_CAST(substr(trim(CAST(v AS VARCHAR)), 2) AS HUGEINT)
                 ELSE TRY_CAST(trim(CAST(v AS VARCHAR)) AS HUGEINT) END
        WHEN regexp_full_match(trim(CAST(v AS VARCHAR)), '[+-]?[0-9]+') THEN TRY_CAST(v AS HUGEINT)
        ELSE NULL END
    WHEN typeof(v) IN ('FLOAT', 'DOUBLE') THEN TRY_CAST(round(TRY_CAST(v AS DOUBLE)) AS HUGEINT)
    WHEN typeof(v) = 'STRUCT(__bq_bignumeric VARCHAR)' THEN TRY_CAST((TRY_CAST(v AS STRUCT(__bq_bignumeric VARCHAR))).__bq_bignumeric AS HUGEINT)
    ELSE TRY_CAST(v AS HUGEINT) END), 1);
CREATE OR REPLACE MACRO bq_internal.cast_bool(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN CASE WHEN v IS NULL THEN NULL WHEN lower(CAST(v AS VARCHAR)) = 'true' THEN true WHEN lower(CAST(v AS VARCHAR)) = 'false' THEN false ELSE CAST('invalid BOOL value' AS BOOLEAN) END
    ELSE CAST(v AS BOOLEAN) END), 1);
CREATE OR REPLACE MACRO bq_internal.safe_cast_bool(n) AS list_extract(list_transform([n], lambda v:
    CASE WHEN typeof(v) = 'VARCHAR' THEN CASE WHEN lower(CAST(v AS VARCHAR)) = 'true' THEN true WHEN lower(CAST(v AS VARCHAR)) = 'false' THEN false ELSE NULL END
    ELSE TRY_CAST(v AS BOOLEAN) END), 1);
CREATE OR REPLACE MACRO bq_internal.big_sign
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(CASE WHEN bq_internal.big_scaled(n) IS NULL THEN NULL WHEN bq_internal.big_scaled(n) < 0 THEN bq_internal.big_scaled(-1) WHEN bq_internal.big_scaled(n) > 0 THEN bq_internal.big_scaled(1) ELSE bq_internal.big_scaled(0) END),
    (n BIGINT) AS CAST(main.sign(n) AS BIGINT),
    (n DOUBLE) AS CASE WHEN isnan(n) THEN n ELSE CAST(main.sign(n) AS DOUBLE) END,
    (n) AS main.sign(n);
CREATE OR REPLACE MACRO bq_internal.variance_pop
    (n DECIMAL(38,9)) AS bq_numeric_variance(CAST(SUM(CAST(bq_big_scaled(CAST(n AS VARCHAR)) AS BIGNUM)) AS VARCHAR), CAST(SUM(CAST(bq_numeric_square(CAST(n AS VARCHAR)) AS BIGNUM)) AS VARCHAR), COUNT(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_numeric_variance(CAST(SUM(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), CAST(SUM(CAST(bq_numeric_square(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), COUNT(n)),
    (n) AS main.var_pop(n);
CREATE OR REPLACE MACRO bq_internal.numeric_binary_stats(a, b, mode) AS
    bq_numeric_binary_stats(
        CAST(sum(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN bq_internal.big_scaled(a) END) AS VARCHAR),
        CAST(sum(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN bq_internal.big_scaled(b) END) AS VARCHAR),
        CAST(sum(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN CAST(bq_numeric_product(CAST(bq_internal.big_scaled(a) AS VARCHAR), CAST(bq_internal.big_scaled(a) AS VARCHAR)) AS BIGNUM) END) AS VARCHAR),
        CAST(sum(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN CAST(bq_numeric_product(CAST(bq_internal.big_scaled(b) AS VARCHAR), CAST(bq_internal.big_scaled(b) AS VARCHAR)) AS BIGNUM) END) AS VARCHAR),
        CAST(sum(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN CAST(bq_numeric_product(CAST(bq_internal.big_scaled(a) AS VARCHAR), CAST(bq_internal.big_scaled(b) AS VARCHAR)) AS BIGNUM) END) AS VARCHAR),
        count(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN 1 END), mode);
CREATE OR REPLACE MACRO bq_internal.covar_pop_checked
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a DECIMAL(38,9), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a BIGINT, b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'pop'),
    (a BIGINT, b BIGINT) AS CASE WHEN count(CASE WHEN a IS NOT NULL AND b IS NOT NULL AND (NOT isfinite(TRY_CAST(a AS DOUBLE)) OR NOT isfinite(TRY_CAST(b AS DOUBLE))) THEN 1 END) > 0 THEN CAST('NaN' AS DOUBLE) ELSE main.covar_pop(a, b) END,
    (a, b) AS CASE WHEN count(CASE WHEN a IS NOT NULL AND b IS NOT NULL AND (NOT isfinite(TRY_CAST(a AS DOUBLE)) OR NOT isfinite(TRY_CAST(b AS DOUBLE))) THEN 1 END) > 0 THEN CAST('NaN' AS DOUBLE) ELSE main.covar_pop(a, b) END;
CREATE OR REPLACE MACRO bq_internal.covar_samp_checked
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a DECIMAL(38,9), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a BIGINT, b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'samp'),
    (a BIGINT, b BIGINT) AS main.covar_samp(a, b),
    (a, b) AS main.covar_samp(a, b);
CREATE OR REPLACE MACRO bq_internal.corr_checked
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a DECIMAL(38,9), b BIGINT) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a BIGINT, b DECIMAL(38,9)) AS bq_internal.numeric_binary_stats(a, b, 'corr'),
    (a BIGINT, b BIGINT) AS CASE WHEN count(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN 1 END) < 2 THEN NULL ELSE main.corr(a, b) END,
    (a, b) AS CASE WHEN count(CASE WHEN a IS NOT NULL AND b IS NOT NULL THEN 1 END) < 2 THEN NULL ELSE main.corr(a, b) END;
CREATE OR REPLACE MACRO bq_internal.round_big(n STRUCT(__bq_bignumeric VARCHAR), places, mode) AS
    bq_internal.big_result(bq_big_round(bq_big_scaled(n.__bq_bignumeric), CAST(places AS BIGINT), mode));
CREATE OR REPLACE MACRO bq_internal.big_round_variable
    (n STRUCT(__bq_bignumeric VARCHAR), places) AS bq_internal.round_big(n, places, 'ROUND_HALF_AWAY_FROM_ZERO'),
    (n, places) AS CASE WHEN typeof(n) IN ('FLOAT', 'DOUBLE') THEN cast_to_type(bq_round_float(TRY_CAST(n AS DOUBLE), CAST(places AS BIGINT)), n) ELSE cast_to_type((bq_internal.round_big(bq_internal.big_cast(n, false, false, true), places, 'ROUND_HALF_AWAY_FROM_ZERO')).__bq_bignumeric, n) END;
CREATE OR REPLACE MACRO bq_internal.big_round
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'ROUND_HALF_AWAY_FROM_ZERO'),
    (n) AS cast_to_type(main.round(n), n),
    (n STRUCT(__bq_bignumeric VARCHAR), places) AS bq_internal.round_big(n, places, 'ROUND_HALF_AWAY_FROM_ZERO'),
    (n, places) AS CASE WHEN typeof(n) IN ('FLOAT', 'DOUBLE') THEN cast_to_type(bq_round_float(TRY_CAST(n AS DOUBLE), CAST(places AS BIGINT)), n) ELSE cast_to_type(main.round(n, CAST(places AS INTEGER)), n) END,
    (n STRUCT(__bq_bignumeric VARCHAR), places, mode) AS bq_internal.round_big(n, places, mode),
    (n DECIMAL(38,9), places, mode) AS CAST(
        (bq_internal.round_big(bq_internal.big_cast(n, false, false, true), places, mode)).__bq_bignumeric
        AS DECIMAL(38,9));
CREATE OR REPLACE MACRO bq_internal.big_trunc
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.round_big(n, 0, 'TRUNC'),
    (n) AS main.trunc(n),
    (n STRUCT(__bq_bignumeric VARCHAR), places) AS bq_internal.round_big(n, places, 'TRUNC'),
    (n DOUBLE, places BIGINT) AS CASE WHEN places < -308 THEN 0.0::DOUBLE WHEN places > 308 THEN n ELSE main.trunc(n, CAST(places AS INTEGER)) END,
    (n, places) AS main.trunc(n, CAST(places AS INTEGER));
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
    (n BIGINT) AS CAST(main.sum(n) AS BIGINT),
    (n INTEGER) AS CAST(main.sum(n) AS BIGINT),
    (n UINTEGER) AS CAST(main.sum(n) AS UBIGINT),
    (n UBIGINT) AS CAST(main.sum(n) AS UBIGINT),
    (n DECIMAL(38,9)) AS CAST(main.sum(n) AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.sum(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.sum(n);
CREATE OR REPLACE MACRO bq_internal.window_min_input
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM),
    (n) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(finite := NOT (typeof(n) IN ('DOUBLE', 'FLOAT') AND coalesce(isnan(TRY_CAST(n AS DOUBLE)), false)), value := n) END;
CREATE OR REPLACE MACRO bq_internal.window_min_result
    (n STRUCT(__bq_bignumeric VARCHAR), value) AS bq_internal.big_result(value),
    (n, value) AS value.value;
CREATE OR REPLACE MACRO bq_internal.big_min
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.min(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS bq_internal.window_min_result(n, main.min(bq_internal.window_min_input(n)));
CREATE OR REPLACE MACRO bq_internal.big_max
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.max(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.max(n);
CREATE OR REPLACE MACRO bq_internal.big_avg
    (n BIGINT) AS main.avg(n),
    (n DOUBLE) AS main.avg(n),
    (n DECIMAL(38,9)) AS CAST((bq_internal.big_result(bq_big_average(CAST(main.sum(bq_internal.big_scaled(n)) AS VARCHAR), CAST(main.count(n) AS BIGINT)))).__bq_bignumeric AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(bq_big_average(CAST(main.sum(CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), CAST(main.count(n) AS BIGINT))),
    (n) AS main.avg(n);
CREATE OR REPLACE MACRO bq_internal.big_sum_distinct
    (n BIGINT) AS CAST(main.sum(DISTINCT n) AS BIGINT),
    (n INTEGER) AS CAST(main.sum(DISTINCT n) AS BIGINT),
    (n UINTEGER) AS CAST(main.sum(DISTINCT n) AS UBIGINT),
    (n UBIGINT) AS CAST(main.sum(DISTINCT n) AS UBIGINT),
    (n DECIMAL(38,9)) AS CAST(main.sum(DISTINCT n) AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.sum(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.sum(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.big_min_distinct
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS main.arg_min(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.min(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS bq_internal.window_min_result(n, main.min(DISTINCT bq_internal.window_min_input(n)));
CREATE OR REPLACE MACRO bq_internal.big_max_distinct
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS main.arg_max(n, bq_internal.range_key(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main.max(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM))),
    (n) AS main.max(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.big_avg_distinct
    (n BIGINT) AS main.avg(DISTINCT n),
    (n DOUBLE) AS main.avg(DISTINCT n),
    (n DECIMAL(38,9)) AS CAST((bq_internal.big_result(bq_big_average(CAST(main.sum(DISTINCT bq_internal.big_scaled(n)) AS VARCHAR), CAST(main.count(DISTINCT n) AS BIGINT)))).__bq_bignumeric AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(bq_big_average(CAST(main.sum(DISTINCT CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM)) AS VARCHAR), CAST(main.count(DISTINCT n) AS BIGINT))),
    (n) AS main.avg(DISTINCT n);
CREATE OR REPLACE MACRO bq_internal.rand() AS main.random();
CREATE OR REPLACE MACRO bq_internal.ieee_divide(x, y) AS main."/"(
    CAST(bq_internal.unwrap_bignumeric(x) AS DOUBLE),
    CAST(bq_internal.unwrap_bignumeric(y) AS DOUBLE));
CREATE OR REPLACE MACRO bq_internal.is_nan(x) AS isnan(x);
CREATE OR REPLACE MACRO bq_internal.is_inf(x) AS isinf(x);
CREATE OR REPLACE MACRO bq_internal.string_cast(x) AS
    CASE WHEN typeof(x) = 'INTERVAL' THEN bq_format_interval(TRY_CAST(CAST(x AS VARCHAR) AS INTERVAL))
        WHEN typeof(x) = 'BLOB' THEN bq_bytes_to_string(TRY_CAST(x AS BLOB), 'utf8')
        WHEN typeof(x) IN ('TIME', 'TIMESTAMP') THEN
          list_extract(list_transform([CAST(x AS VARCHAR)], lambda s:
            CASE WHEN contains(s, '.') THEN rpad(s, CAST(length(s) +
              CASE WHEN length(split_part(s, '.', 2)) <= 3 THEN 3 ELSE 6 END - length(split_part(s, '.', 2)) AS INTEGER), '0')
            ELSE s END), 1)
        WHEN typeof(x) = 'STRUCT(__bq_bignumeric VARCHAR)' THEN json_extract_string(to_json(x), '$.__bq_bignumeric')
        WHEN starts_with(typeof(x), 'DECIMAL') AND contains(CAST(x AS VARCHAR), '.')
        THEN rtrim(rtrim(CAST(x AS VARCHAR), '0'), '.')
        ELSE CAST(x AS VARCHAR) END;
CREATE OR REPLACE MACRO bq_internal.safe_string_cast(x) AS
    CASE WHEN typeof(x) = 'BLOB' THEN TRY(bq_bytes_to_string(TRY_CAST(x AS BLOB), 'utf8'))
        ELSE bq_internal.string_cast(x) END;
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
CREATE OR REPLACE MACRO bq_internal.window_numeric_input
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM),
    (n) AS n;
CREATE OR REPLACE MACRO bq_internal.window_avg_input
    (n BIGINT) AS n,
    (n DOUBLE) AS n,
    (n DECIMAL(38,9)) AS bq_internal.big_scaled(n),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM),
    (n) AS n;
CREATE OR REPLACE MACRO bq_internal.window_numeric_sum
    (n BIGINT, value) AS CAST(value AS BIGINT),
    (n INTEGER, value) AS CAST(value AS BIGINT),
    (n UINTEGER, value) AS CAST(value AS UBIGINT),
    (n UBIGINT, value) AS CAST(value AS UBIGINT),
    (n DECIMAL(38,9), value) AS CAST(value AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR), value) AS bq_internal.big_result(value),
    (n, value) AS value;
CREATE OR REPLACE MACRO bq_internal.window_numeric_result
    (n STRUCT(__bq_bignumeric VARCHAR), value) AS bq_internal.big_result(value),
    (n, value) AS value;
CREATE OR REPLACE MACRO bq_internal.window_max_input
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n) AS bq_internal.window_numeric_input(n);
CREATE OR REPLACE MACRO bq_internal.window_min_range_input
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN n IS NULL THEN NULL ELSE struct_pack(key := bq_internal.range_key(n), value := n) END,
    (n) AS bq_internal.window_min_input(n);
CREATE OR REPLACE MACRO bq_internal.window_max_result
    (n STRUCT(__bq_range_start DATE, __bq_range_end DATE), value) AS value.value,
    (n STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), value) AS value.value,
    (n STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), value) AS value.value,
    (n, value) AS bq_internal.window_numeric_result(n, value);
CREATE OR REPLACE MACRO bq_internal.window_numeric_avg
    (n BIGINT, native_avg, total, count) AS native_avg,
    (n DOUBLE, native_avg, total, count) AS native_avg,
    (n DECIMAL(38,9), native_avg, total, count) AS CAST((bq_internal.big_result(bq_big_average(CAST(total AS VARCHAR), CAST(count AS BIGINT)))).__bq_bignumeric AS DECIMAL(38,9)),
    (n STRUCT(__bq_bignumeric VARCHAR), native_avg, total, count) AS bq_internal.big_result(bq_big_average(CAST(total AS VARCHAR), CAST(count AS BIGINT))),
    (n, native_avg, total, count) AS native_avg;

CREATE OR REPLACE MACRO bq_internal.stat_eq(a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(TRY_CAST(a AS DOUBLE)) OR isnan(TRY_CAST(b AS DOUBLE)) THEN false ELSE main."="(a,b) END;
CREATE OR REPLACE MACRO bq_internal.stat_lt(a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(TRY_CAST(a AS DOUBLE)) OR isnan(TRY_CAST(b AS DOUBLE)) THEN false ELSE main."<"(a,b) END;
CREATE OR REPLACE MACRO bq_internal.stat_le(a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(TRY_CAST(a AS DOUBLE)) OR isnan(TRY_CAST(b AS DOUBLE)) THEN false ELSE main."<="(a,b) END;
CREATE OR REPLACE MACRO bq_internal.stat_gt(a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(TRY_CAST(a AS DOUBLE)) OR isnan(TRY_CAST(b AS DOUBLE)) THEN false ELSE main.">"(a,b) END;
CREATE OR REPLACE MACRO bq_internal.stat_ge(a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(TRY_CAST(a AS DOUBLE)) OR isnan(TRY_CAST(b AS DOUBLE)) THEN false ELSE main.">="(a,b) END;

CREATE OR REPLACE MACRO bq_internal.countif_bool(n BOOLEAN) AS n;

CREATE OR REPLACE MACRO bq_internal.approx_quantiles(values, n) AS
    list_extract(list_transform([values], lambda vals:
        CASE WHEN vals IS NULL THEN NULL
             WHEN n IS NULL OR n <= 0 OR n > 100000 THEN error('invalid quantile count')
             ELSE list_transform(range(0, n + 1), lambda i:
                list_extract(vals, CAST(floor(i * (len(vals) - 1) / n + 0.5) AS BIGINT) + 1))
        END), 1);

CREATE OR REPLACE MACRO bq_internal.top_weight
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN bq_internal.big_scaled(n) < 0 THEN error('invalid weight') ELSE n END,
    (n) AS CASE WHEN n < 0 OR isnan(TRY_CAST(n AS DOUBLE)) THEN error('invalid weight') ELSE n END;

CREATE OR REPLACE MACRO bq_internal.percentile_disc_exact(values, q) AS
    CASE WHEN q IS NULL THEN NULL
         WHEN typeof(q) NOT IN ('TINYINT', 'SMALLINT', 'INTEGER', 'BIGINT', 'UTINYINT', 'USMALLINT', 'UINTEGER', 'UBIGINT', 'FLOAT', 'DOUBLE', 'STRUCT(__bq_bignumeric VARCHAR)') AND NOT starts_with(typeof(q), 'DECIMAL(') THEN error('invalid percentile')
         WHEN typeof(q) IN ('FLOAT', 'DOUBLE') AND (TRY_CAST(q AS DOUBLE) < 0 OR TRY_CAST(q AS DOUBLE) > 1 OR isnan(TRY_CAST(q AS DOUBLE))) THEN error('invalid percentile')
         WHEN bq_big_percentile_index(bq_internal.aggregate_numeric_text(q), coalesce(len(values), 0)) IS NULL THEN NULL
         ELSE list_extract(values, bq_big_percentile_index(bq_internal.aggregate_numeric_text(q), len(values))) END;
CREATE OR REPLACE MACRO bq_internal.percentile_disc_result
    (n STRUCT(__bq_bignumeric VARCHAR), q STRUCT(__bq_bignumeric VARCHAR), native, values) AS bq_internal.percentile_disc_exact(values, q),
    (n STRUCT(__bq_bignumeric VARCHAR), q DECIMAL(38,9), native, values) AS bq_internal.percentile_disc_exact(values, q),
    (n STRUCT(__bq_bignumeric VARCHAR), q, native, values) AS bq_internal.percentile_disc_exact(values, q),
    (n, q STRUCT(__bq_bignumeric VARCHAR), native, values) AS bq_internal.percentile_disc_exact(values, q),
    (n, q DECIMAL(38,9), native, values) AS bq_internal.percentile_disc_exact(values, q),
    (n, q, native, values) AS CASE WHEN typeof(q) IN ('VARCHAR', 'BOOLEAN', 'BLOB') THEN error('invalid percentile') ELSE native END;
CREATE OR REPLACE MACRO bq_internal.percentile_respect_disc(values, q) AS
    CASE WHEN q IS NULL THEN NULL WHEN q < 0 OR q > 1 OR isnan(q) THEN error('invalid percentile')
    ELSE list_extract(values, greatest(1, CAST(ceil(main."*"(q, len(values))) AS BIGINT))) END;
CREATE OR REPLACE MACRO bq_internal.percentile_numeric(values, q) AS
    list_extract(list_transform([struct_pack(a := values, q := q)], lambda x:
        CASE WHEN x.q IS NULL OR x.a IS NULL THEN NULL
             WHEN main."<"(x.q, CAST(0 AS DECIMAL(38,9))) OR main.">"(x.q, CAST(1 AS DECIMAL(38,9))) THEN error('invalid percentile')
             ELSE list_extract(list_transform([main."*"(x.q, CAST(main."-"(len(x.a), 1) AS DECIMAL(18,0)))], lambda p:
               CASE WHEN list_extract(x.a, CAST(floor(p) AS BIGINT) + 1) IS NULL THEN list_extract(x.a, CAST(ceil(p) AS BIGINT) + 1)
                    WHEN list_extract(x.a, CAST(ceil(p) AS BIGINT) + 1) IS NULL THEN list_extract(x.a, CAST(floor(p) AS BIGINT) + 1)
                    ELSE CAST(bq_numeric_interpolate(CAST(list_extract(x.a, CAST(floor(p) AS BIGINT) + 1) AS VARCHAR), CAST(list_extract(x.a, CAST(ceil(p) AS BIGINT) + 1) AS VARCHAR), CAST(main."-"(p, CAST(floor(p) AS DECIMAL(38,9))) AS VARCHAR)) AS DECIMAL(38,9)) END), 1)
        END), 1);
CREATE OR REPLACE MACRO bq_internal.percentile_as_double
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CAST(n.__bq_bignumeric AS DOUBLE),
    (n) AS CAST(n AS DOUBLE);
CREATE OR REPLACE MACRO bq_internal.percentile_big(values, q) AS
    list_extract(list_transform([bq_big_percentile(
        list_transform(values, lambda v: bq_internal.aggregate_numeric_text(v)),
        bq_internal.aggregate_numeric_text(q))], lambda v:
        CASE WHEN v IS NULL THEN NULL ELSE struct_pack(__bq_bignumeric := v) END), 1);
CREATE OR REPLACE MACRO bq_internal.percentile_numeric_or_native
    (n STRUCT(__bq_bignumeric VARCHAR), q STRUCT(__bq_bignumeric VARCHAR), native, values, floating) AS bq_internal.percentile_big(values, q),
    (n STRUCT(__bq_bignumeric VARCHAR), q DECIMAL(38,9), native, values, floating) AS bq_internal.percentile_big(values, q),
    (n STRUCT(__bq_bignumeric VARCHAR), q BIGINT, native, values, floating) AS bq_internal.percentile_big(values, q),
    (n STRUCT(__bq_bignumeric VARCHAR), q DOUBLE, native, values, floating) AS floating,
    (n STRUCT(__bq_bignumeric VARCHAR), q FLOAT, native, values, floating) AS floating,
    (n DECIMAL(38,9), q STRUCT(__bq_bignumeric VARCHAR), native, values, floating) AS bq_internal.percentile_big(values, q),
    (n BIGINT, q STRUCT(__bq_bignumeric VARCHAR), native, values, floating) AS bq_internal.percentile_big(values, q),
    (n DECIMAL(38,9), q DECIMAL(38,9), native, values, floating) AS bq_internal.percentile_numeric(values, q),
    (n DECIMAL(38,9), q DOUBLE, native, values, floating) AS floating,
    (n DECIMAL(38,9), q FLOAT, native, values, floating) AS floating,
    (n BIGINT, q, native, values, floating) AS native,
    (n DOUBLE, q, native, values, floating) AS native,
    (n FLOAT, q, native, values, floating) AS native,
    (n, q, native, values, floating) AS native;
CREATE OR REPLACE MACRO bq_internal.percentile_order_input
    (n BIGINT) AS n,
    (n DECIMAL(38,9)) AS n,
    (n STRUCT(__bq_bignumeric VARCHAR)) AS n,
    (n DOUBLE) AS CASE WHEN isnan(n) THEN CAST('-Infinity' AS DOUBLE) ELSE n END,
    (n) AS n;
CREATE OR REPLACE MACRO bq_internal.percentile_order_result
    (n BIGINT, result, nan_rank) AS result,
    (n DECIMAL(38,9), result, nan_rank) AS result,
    (n STRUCT(__bq_bignumeric VARCHAR), result, nan_rank) AS result,
    (n DOUBLE, result, nan_rank) AS CASE WHEN nan_rank THEN CAST('NaN' AS DOUBLE) ELSE result END,
    (n, result, nan_rank) AS result;
CREATE OR REPLACE MACRO bq_internal.percentile_respect_cont(values, q) AS
    list_extract(list_transform([values], lambda a:
        CASE WHEN q IS NULL THEN NULL WHEN q < 0 OR q > 1 OR isnan(q) THEN error('invalid percentile')
        ELSE list_extract(list_transform([main."*"(q, main."-"(len(a), 1))], lambda pos:
            CASE WHEN floor(pos) = ceil(pos) THEN list_extract(a, main."+"(CAST(floor(pos) AS BIGINT), 1))
                 WHEN list_extract(a, main."+"(CAST(floor(pos) AS BIGINT), 1)) IS NULL THEN list_extract(a, main."+"(CAST(ceil(pos) AS BIGINT), 1))
                 WHEN list_extract(a, main."+"(CAST(ceil(pos) AS BIGINT), 1)) IS NULL THEN list_extract(a, main."+"(CAST(floor(pos) AS BIGINT), 1))
                 ELSE main."+"(main."*"(list_extract(a, main."+"(CAST(floor(pos) AS BIGINT), 1)), main."-"(ceil(pos), pos)), main."*"(list_extract(a, main."+"(CAST(ceil(pos) AS BIGINT), 1)), main."-"(pos, floor(pos)))) END), 1)
        END), 1);
CREATE OR REPLACE MACRO bq_internal.variance_pop_checked
    (n DECIMAL(38,9)) AS bq_internal.variance_pop(n),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.variance_pop(n),
    (n DOUBLE) AS CASE WHEN count_if(NOT isfinite(n)) > 0 THEN 'NaN'::DOUBLE ELSE main.var_pop(n) END,
    (n) AS main.var_pop(n);
CREATE OR REPLACE MACRO bq_internal.variance_samp_checked
    (n DECIMAL(38,9)) AS CASE WHEN count(n) < 2 THEN NULL ELSE main."*"(bq_internal.variance_pop(n), main."/"(CAST(count(n) AS DOUBLE), CAST(main."-"(count(n), 1::BIGINT) AS DOUBLE))) END,
    (n STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN count(n) < 2 THEN NULL ELSE main."*"(bq_internal.variance_pop(n), main."/"(CAST(count(n) AS DOUBLE), CAST(main."-"(count(n), 1::BIGINT) AS DOUBLE))) END,
    (n DOUBLE) AS CASE WHEN count(n) < 2 THEN NULL WHEN count_if(NOT isfinite(n)) > 0 THEN 'NaN'::DOUBLE ELSE main.var_samp(n) END,
    (n) AS main.var_samp(n);
CREATE OR REPLACE MACRO bq_internal.stddev_pop_checked
    (n DOUBLE) AS bq_stddev_pop_float(n),
    (n DECIMAL(38,9)) AS sqrt(bq_internal.variance_pop(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS sqrt(bq_internal.variance_pop(n)),
    (n) AS main.stddev_pop(n);
CREATE OR REPLACE MACRO bq_internal.stddev_samp_checked
    (n DOUBLE) AS bq_stddev_samp_float(n),
    (n DECIMAL(38,9)) AS sqrt(bq_internal.variance_samp_checked(n)),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS sqrt(bq_internal.variance_samp_checked(n)),
    (n) AS main.stddev_samp(n);
CREATE OR REPLACE MACRO bq_internal.interval_int(value BIGINT) AS value;
CREATE OR REPLACE MACRO bq_internal.checked_interval(value INTERVAL) AS
    list_extract(list_transform([value], lambda v:
        CASE WHEN v IS NULL THEN NULL
             WHEN bq_interval_check(date_part('year', v) * 12 + date_part('month', v),
                 date_part('day', v), date_part('hour', v) * 3600000000 + date_part('minute', v) * 60000000 + date_part('microsecond', v))
             THEN v END), 1);

CREATE OR REPLACE MACRO bq_internal.window_stat_input
    (n BIGINT) AS CAST(n AS DOUBLE),
    (n INTEGER) AS CAST(n AS DOUBLE),
    (n UINTEGER) AS CAST(n AS DOUBLE),
    (n UBIGINT) AS CAST(n AS DOUBLE),
    (n FLOAT) AS CAST(n AS DOUBLE),
    (n DOUBLE) AS n,
    (n DECIMAL(38,9)) AS CAST(n AS VARCHAR),
    (n STRUCT(__bq_bignumeric VARCHAR)) AS n.__bq_bignumeric,
    (n) AS CAST(n AS DOUBLE);
CREATE OR REPLACE MACRO bq_internal.window_stat_pair_input
    (a BIGINT, b BIGINT) AS CAST(a AS DOUBLE),
    (a BIGINT, b DOUBLE) AS CAST(a AS DOUBLE),
    (a DOUBLE, b BIGINT) AS a,
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST(a AS VARCHAR),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS CAST(a AS VARCHAR),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS a.__bq_bignumeric,
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS a.__bq_bignumeric,
    (a BIGINT, b DECIMAL(38,9)) AS CAST(a AS VARCHAR),
    (a DECIMAL(38,9), b BIGINT) AS CAST(a AS VARCHAR),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS CAST(a AS VARCHAR),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS a.__bq_bignumeric,
    (a DOUBLE, b DOUBLE) AS a,
    (a DECIMAL(38,9), b DOUBLE) AS CAST(a AS DOUBLE),
    (a DOUBLE, b DECIMAL(38,9)) AS a,
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CAST(a.__bq_bignumeric AS DOUBLE),
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS a,
    (a, b) AS CAST(bq_internal.unwrap_bignumeric(a) AS DOUBLE);
