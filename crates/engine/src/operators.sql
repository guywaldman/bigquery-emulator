CREATE OR REPLACE MACRO bq_internal.field_at(a, i) AS struct_extract_at(a, i + 1);
CREATE OR REPLACE MACRO bq_internal.subscript(a, i BIGINT) AS
    CASE WHEN starts_with(typeof(a), 'STRUCT(__bq_map ') THEN error('MAP subscript is not supported') ELSE
    a[CASE WHEN i IS NULL OR a IS NULL THEN NULL
           WHEN typeof(a) = 'JSON' THEN IF(i < 0, NULL, i)
           WHEN i < 0 OR i >= len(a) THEN error('array index out of bounds: ' || CAST(i AS VARCHAR))
           ELSE i + 1 END] END,
    (a, i VARCHAR) AS CASE WHEN typeof(a) = 'JSON' THEN
        CASE WHEN json_type(a) = 'OBJECT' THEN main.json_extract(a, '/' || replace(replace(i, '~', '~0'), '/', '~1')) END
        WHEN starts_with(typeof(a), 'STRUCT(__bq_map ') THEN error('MAP subscript is not supported') ELSE a[i] END;
CREATE OR REPLACE MACRO bq_internal.range_frame_key
    (v BIGINT) AS CAST(v AS HUGEINT),
    (v INTEGER) AS CAST(v AS HUGEINT),
    (v UINTEGER) AS CAST(v AS HUGEINT),
    (v UBIGINT) AS CAST(v AS HUGEINT),
    (v HUGEINT) AS v,
    (v DECIMAL(38,9)) AS CAST(replace(CAST(v AS VARCHAR), '.', '') AS HUGEINT),
    (v) AS v;
CREATE OR REPLACE MACRO bq_internal.range_frame_required(n) AS
    CASE WHEN n IS NULL THEN cast_to_type('__bq_null_window_offset__', n) ELSE n END;
CREATE OR REPLACE MACRO bq_internal.range_frame_offset
    (v DECIMAL(38,9), n, subtracting) AS
      list_extract(list_transform([struct_pack(
        k := CAST(replace(CAST(v AS VARCHAR), '.', '') AS HUGEINT),
        d := CAST(replace(CAST(CAST(bq_internal.range_frame_required(n) AS DECIMAL(38,9)) AS VARCHAR), '.', '') AS HUGEINT)
      )], lambda x:
        CASE WHEN main."<"(x.d, CAST(0 AS HUGEINT)) OR x.k IS NULL THEN x.d
          WHEN subtracting AND main."<"(x.k, CAST(0 AS HUGEINT)) AND main.">"(x.d, main."+"(CAST('170141183460469231731687303715884105727' AS HUGEINT), x.k))
            THEN main."+"(CAST('170141183460469231731687303715884105727' AS HUGEINT), x.k)
          WHEN NOT subtracting AND main.">"(x.k, CAST(0 AS HUGEINT)) AND main.">"(x.d, main."-"(CAST('170141183460469231731687303715884105727' AS HUGEINT), x.k))
            THEN main."-"(CAST('170141183460469231731687303715884105727' AS HUGEINT), x.k)
          ELSE x.d END), 1),
    (v BIGINT, n, subtracting) AS bq_internal.range_frame_required(n),
    (v INTEGER, n, subtracting) AS bq_internal.range_frame_required(n),
    (v UINTEGER, n, subtracting) AS bq_internal.range_frame_required(n),
    (v UBIGINT, n, subtracting) AS bq_internal.range_frame_required(n),
    (v HUGEINT, n, subtracting) AS bq_internal.range_frame_required(n),
    (v FLOAT, n, subtracting) AS bq_internal.range_frame_required(n),
    (v DOUBLE, n, subtracting) AS bq_internal.range_frame_required(n),
    (v, n, subtracting) AS bq_internal.range_frame_required(n);
CREATE OR REPLACE MACRO bq_internal.range_key(r) AS
    struct_pack(lower_present := r.__bq_range_start IS NOT NULL, lower_bound := r.__bq_range_start,
                upper_missing := r.__bq_range_end IS NULL, upper_bound := r.__bq_range_end);
CREATE OR REPLACE MACRO bq_internal.sort_key
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE bq_internal.range_key(v) END), 1),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE bq_internal.range_key(v) END), 1),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE bq_internal.range_key(v) END), 1),
    (r STRUCT(__bq_bignumeric VARCHAR)) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE bq_internal.big_scaled(v) END), 1),
    (r INTEGER) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE struct_pack(finite := true, value := v) END), 1),
    (r) AS list_extract(list_transform([r], lambda v: CASE WHEN v IS NULL THEN NULL ELSE struct_pack(
        finite := NOT (typeof(v) IN ('FLOAT', 'DOUBLE') AND coalesce(isnan(TRY_CAST(v AS DOUBLE)), false)), value := v) END), 1);
CREATE OR REPLACE MACRO bq_internal.eq
    (a BIGINT, b BIGINT) AS a = b,
    (a BOOLEAN, b BOOLEAN) AS a = b,
    (a DATE, b DATE) AS a = b,
    (a TIMESTAMP, b TIMESTAMP) AS a = b,
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS a = b,
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE a.__bq_range_start IS NOT DISTINCT FROM b.__bq_range_start AND a.__bq_range_end IS NOT DISTINCT FROM b.__bq_range_end END,
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE a.__bq_range_start IS NOT DISTINCT FROM b.__bq_range_start AND a.__bq_range_end IS NOT DISTINCT FROM b.__bq_range_end END,
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE a.__bq_range_start IS NOT DISTINCT FROM b.__bq_range_start AND a.__bq_range_end IS NOT DISTINCT FROM b.__bq_range_end END,
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(b) THEN false ELSE CAST(a.__bq_bignumeric AS DOUBLE) = b END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(a) THEN false ELSE a = CAST(b.__bq_bignumeric AS DOUBLE) END,
    (a, b) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false
         WHEN regexp_matches(typeof(a), '(^| )JSON($|,|\))') OR regexp_matches(typeof(b), '(^| )JSON($|,|\))')
         THEN error('JSON is not comparable')
         WHEN starts_with(typeof(a), 'STRUCT(') AND starts_with(typeof(b), 'STRUCT(')
         THEN CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_struct_eq(a, b) END
         ELSE a = b END;
CREATE OR REPLACE MACRO bq_internal.aggregate_numeric_text(a) AS
    CASE WHEN starts_with(typeof(a), 'STRUCT(') THEN json_extract_string(to_json(a), '$.__bq_bignumeric')
         ELSE CAST(a AS VARCHAR) END;
CREATE OR REPLACE MACRO bq_internal.aggregate_eq(a, b) AS
    CASE WHEN typeof(a) IN ('DOUBLE', 'FLOAT') THEN CAST(bq_internal.aggregate_numeric_text(a) AS DOUBLE) = CAST(b AS DOUBLE)
         ELSE CAST(bq_big_scaled(bq_internal.aggregate_numeric_text(a)) AS BIGNUM) = CAST(bq_big_scaled(CAST(b AS VARCHAR)) AS BIGNUM) END;
CREATE OR REPLACE MACRO bq_internal.aggregate_lt(a, b) AS
    CASE WHEN typeof(a) IN ('DOUBLE', 'FLOAT') THEN CAST(bq_internal.aggregate_numeric_text(a) AS DOUBLE) < CAST(b AS DOUBLE)
         ELSE CAST(bq_big_scaled(bq_internal.aggregate_numeric_text(a)) AS BIGNUM) < CAST(bq_big_scaled(CAST(b AS VARCHAR)) AS BIGNUM) END;
CREATE OR REPLACE MACRO bq_internal.aggregate_le(a, b) AS
    CASE WHEN typeof(a) IN ('DOUBLE', 'FLOAT') THEN CAST(bq_internal.aggregate_numeric_text(a) AS DOUBLE) <= CAST(b AS DOUBLE)
         ELSE CAST(bq_big_scaled(bq_internal.aggregate_numeric_text(a)) AS BIGNUM) <= CAST(bq_big_scaled(CAST(b AS VARCHAR)) AS BIGNUM) END;
CREATE OR REPLACE MACRO bq_internal.aggregate_gt(a, b) AS
    CASE WHEN typeof(a) IN ('DOUBLE', 'FLOAT') THEN CAST(bq_internal.aggregate_numeric_text(a) AS DOUBLE) > CAST(b AS DOUBLE)
         ELSE CAST(bq_big_scaled(bq_internal.aggregate_numeric_text(a)) AS BIGNUM) > CAST(bq_big_scaled(CAST(b AS VARCHAR)) AS BIGNUM) END;
CREATE OR REPLACE MACRO bq_internal.aggregate_ge(a, b) AS
    CASE WHEN typeof(a) IN ('DOUBLE', 'FLOAT') THEN CAST(bq_internal.aggregate_numeric_text(a) AS DOUBLE) >= CAST(b AS DOUBLE)
         ELSE CAST(bq_big_scaled(bq_internal.aggregate_numeric_text(a)) AS BIGNUM) >= CAST(bq_big_scaled(CAST(b AS VARCHAR)) AS BIGNUM) END;
CREATE OR REPLACE MACRO bq_internal.orderable
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS bq_internal.range_key(a),
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS bq_internal.range_key(a),
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS bq_internal.range_key(a),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CAST(a.__bq_bignumeric AS DOUBLE),
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS a,
    (a STRUCT(__bq_bignumeric VARCHAR), b) AS bq_internal.big_scaled(a),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a),
    (a, b) AS CASE WHEN typeof(a) = 'JSON' OR starts_with(typeof(a), 'STRUCT(') THEN error('type is not orderable') ELSE a END;
CREATE OR REPLACE MACRO bq_internal.lt
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) < bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) < bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) < bq_internal.range_key(b) END,
    (a BIGINT, b BIGINT) AS a < b,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.big_scaled(a) < bq_internal.big_scaled(b),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) < bq_internal.big_scaled(b),
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL
           WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false
           ELSE bq_internal.orderable(a,b) < bq_internal.orderable(b,a) END;
CREATE OR REPLACE MACRO bq_internal.le
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) <= bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) <= bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) <= bq_internal.range_key(b) END,
    (a BIGINT, b BIGINT) AS a <= b,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.big_scaled(a) <= bq_internal.big_scaled(b),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) <= bq_internal.big_scaled(b),
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL
           WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false
           ELSE bq_internal.orderable(a,b) <= bq_internal.orderable(b,a) END;
CREATE OR REPLACE MACRO bq_internal.gt
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) > bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) > bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) > bq_internal.range_key(b) END,
    (a BIGINT, b BIGINT) AS a > b,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.big_scaled(a) > bq_internal.big_scaled(b),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) > bq_internal.big_scaled(b),
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL
           WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false
           ELSE bq_internal.orderable(a,b) > bq_internal.orderable(b,a) END;
CREATE OR REPLACE MACRO bq_internal.ge
    (a STRUCT(__bq_range_start DATE, __bq_range_end DATE), b STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) >= bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), b STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) >= bq_internal.range_key(b) END,
    (a STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), b STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.range_key(a) >= bq_internal.range_key(b) END,
    (a BIGINT, b BIGINT) AS a >= b,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_internal.big_scaled(a) >= bq_internal.big_scaled(b),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) >= bq_internal.big_scaled(b),
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL
           WHEN ((typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE)))) THEN false
           ELSE bq_internal.orderable(a,b) >= bq_internal.orderable(b,a) END;
CREATE OR REPLACE MACRO bq_internal.to_bytes(a VARCHAR) AS encode(a),
    (a BLOB) AS a;
CREATE OR REPLACE MACRO bq_internal.byte_length(a VARCHAR) AS octet_length(encode(a)),
    (a BLOB) AS octet_length(a);
CREATE OR REPLACE MACRO bq_internal."^"(a BIGINT, b BIGINT) AS xor(a, b),
    (a BLOB, b BLOB) AS CAST(xor(CAST(a AS BIT), CAST(b AS BIT)) AS BLOB);
CREATE OR REPLACE MACRO bq_internal."&"(a BIGINT, b BIGINT) AS main."&"(a, b),
    (a BLOB, b BLOB) AS CAST(main."&"(CAST(a AS BIT), CAST(b AS BIT)) AS BLOB);
CREATE OR REPLACE MACRO bq_internal."|"(a BIGINT, b BIGINT) AS main."|"(a, b),
    (a BLOB, b BLOB) AS CAST(main."|"(CAST(a AS BIT), CAST(b AS BIT)) AS BLOB);
CREATE OR REPLACE MACRO bq_internal."~"(a BIGINT) AS main."~"(a),
    (a BLOB) AS CAST(main."~"(CAST(a AS BIT)) AS BLOB);
CREATE OR REPLACE MACRO bq_internal.checked_float(lhs, rhs, result, safe) AS
    CASE WHEN isfinite(TRY_CAST(lhs AS DOUBLE)) AND isfinite(TRY_CAST(rhs AS DOUBLE))
              AND NOT isfinite(TRY_CAST(result AS DOUBLE))
         THEN CASE WHEN safe THEN NULL ELSE cast_to_type(bq_arithmetic_error('floating point overflow'), result) END
         ELSE result END;
CREATE OR REPLACE MACRO bq_internal."/"
    (a INTERVAL, b BIGINT) AS bq_divide_interval(a, b),
    (a DECIMAL(38,9), b BIGINT) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'divide') AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'divide') AS DECIMAL(38,9)),
    (a BIGINT, b BIGINT) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN b = 0 THEN bq_arithmetic_error('division by zero') ELSE main."/"(a,b) END,
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'divide') AS DECIMAL(38,9)),
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'divide'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'divide'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN b = 0 THEN bq_arithmetic_error('division by zero') WHEN NOT isfinite(main."/"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN bq_arithmetic_error('floating point overflow') ELSE main."/"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN CAST(b.__bq_bignumeric AS DOUBLE) = 0 THEN bq_arithmetic_error('division by zero') WHEN NOT isfinite(main."/"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN bq_arithmetic_error('floating point overflow') ELSE main."/"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        CASE WHEN v.x IS NULL OR v.y IS NULL THEN NULL WHEN v.y = 0 THEN cast_to_type(bq_arithmetic_error('division by zero'), main."/"(v.x, v.y))
             ELSE bq_internal.checked_float(v.x, v.y, main."/"(v.x, v.y), false) END), 1);
CREATE OR REPLACE MACRO bq_internal.shift_bits(a, b) AS
    main."&"(main."<<"(CAST(a AS HUGEINT) + CASE WHEN a < 0 THEN 18446744073709551616::HUGEINT ELSE 0 END, b), 18446744073709551615::HUGEINT);
CREATE OR REPLACE MACRO bq_internal."<<"(a BIGINT, b BIGINT) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
         WHEN b < 0 THEN error('negative shift')
         WHEN b >= 64 THEN 0
         WHEN bq_internal.shift_bits(a, b) >= 9223372036854775808::HUGEINT THEN CAST(bq_internal.shift_bits(a, b) - 18446744073709551616::HUGEINT AS BIGINT)
         ELSE CAST(bq_internal.shift_bits(a, b) AS BIGINT) END,
    (a BLOB, b BIGINT) AS CASE WHEN b < 0 THEN error('negative shift') ELSE CAST(main."<<"(CAST(a AS BIT), CAST(least(b, bit_length(CAST(a AS BIT))) AS INTEGER)) AS BLOB) END;
CREATE OR REPLACE MACRO bq_internal.">>"(a BIGINT, b BIGINT) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
         WHEN b < 0 THEN error('negative shift')
         WHEN b >= 64 THEN 0
         WHEN b = 0 THEN CAST(a AS BIGINT)
         ELSE CAST(main.">>"(CAST(a AS HUGEINT) + CASE WHEN a < 0 THEN 18446744073709551616::HUGEINT ELSE 0 END, b) AS BIGINT) END,
    (a BLOB, b BIGINT) AS CASE WHEN b < 0 THEN error('negative shift') ELSE CAST(main.">>"(CAST(a AS BIT), CAST(least(b, bit_length(CAST(a AS BIT))) AS INTEGER)) AS BLOB) END;
CREATE OR REPLACE MACRO bq_internal.array_offset(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL THEN NULL
         WHEN i < 0 OR i >= array_length(a) THEN error('array index out of bounds: ' || CAST(i AS VARCHAR))
         ELSE main.list_extract(a, i + 1) END;
CREATE OR REPLACE MACRO bq_internal.array_ordinal(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL THEN NULL
         WHEN i < 1 OR i > array_length(a) THEN error('array index out of bounds: ' || CAST(i AS VARCHAR))
         ELSE main.list_extract(a, i) END;
CREATE OR REPLACE MACRO bq_internal.array_safe_offset(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL OR i < 0 THEN NULL ELSE main.list_extract(a, i + 1) END;
CREATE OR REPLACE MACRO bq_internal.array_safe_ordinal(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL OR i < 1 THEN NULL ELSE main.list_extract(a, i) END;
CREATE OR REPLACE MACRO bq_internal.quantified_native_order(a, b, op) AS
    CASE op WHEN '<' THEN main."<"(a, b) WHEN '<=' THEN main."<="(a, b)
            WHEN '>' THEN main.">"(a, b) ELSE main.">="(a, b) END;
CREATE OR REPLACE MACRO bq_internal.quantified_order(a, b, op) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
    WHEN (typeof(a) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(a AS DOUBLE))) OR
         (typeof(b) IN ('FLOAT', 'DOUBLE') AND isnan(TRY_CAST(b AS DOUBLE))) THEN false
    WHEN starts_with(typeof(a), 'STRUCT(') OR starts_with(typeof(b), 'STRUCT(') THEN error('type is not orderable')
    WHEN ends_with(typeof(a), '[]') OR ends_with(typeof(b), '[]') THEN
        list_extract(list_transform([struct_pack(
            text_a := TRY_CAST(a AS VARCHAR[]), text_b := TRY_CAST(b AS VARCHAR[]),
            int_a := TRY_CAST(a AS BIGINT[]), int_b := TRY_CAST(b AS BIGINT[])
        )], lambda q:
            CASE WHEN q.text_a IS NULL OR q.text_b IS NULL THEN error('unsupported quantified array ordering')
            WHEN list_count(q.text_a) = len(q.text_a) AND list_count(q.text_b) = len(q.text_b)
                THEN bq_internal.quantified_native_order(a, b, op)
            WHEN typeof(a) IN ('BIGINT[]', 'INTEGER[]', 'UINTEGER[]', 'UBIGINT[]', '"NULL"[]', 'NULL[]')
                 AND typeof(b) IN ('BIGINT[]', 'INTEGER[]', 'UINTEGER[]', 'UBIGINT[]', '"NULL"[]', 'NULL[]') THEN
                CASE WHEN list_count(q.int_a) <> list_count(q.text_a) OR list_count(q.int_b) <> list_count(q.text_b)
                    THEN error('unsupported quantified array element')
                ELSE list_extract(list_transform([struct_pack(first_diff := list_extract(
                    list_filter(list_zip(q.int_a, q.int_b, true), lambda pair:
                        struct_extract_at(pair, 1) IS NULL OR struct_extract_at(pair, 2) IS NULL OR
                        struct_extract_at(pair, 1) <> struct_extract_at(pair, 2)), 1))], lambda first:
                    CASE WHEN first.first_diff IS NULL THEN bq_internal.quantified_native_order(a, b, op)
                         WHEN struct_extract_at(first.first_diff, 1) IS NULL OR struct_extract_at(first.first_diff, 2) IS NULL THEN NULL
                         ELSE bq_internal.quantified_native_order(a, b, op) END), 1) END
            ELSE error('unsupported quantified array ordering with NULL') END), 1)
    ELSE bq_internal.quantified_native_order(a, b, op) END;
CREATE OR REPLACE MACRO bq_internal.json_subscript(a JSON, i BIGINT) AS
    CASE WHEN i < 0 OR json_type(a) <> 'ARRAY' THEN NULL ELSE main.json_extract(a, i) END,
    (a JSON, i VARCHAR) AS CASE WHEN json_type(a) = 'OBJECT' THEN main.json_extract(a, '/' || replace(replace(i, '~', '~0'), '/', '~1')) END;
CREATE OR REPLACE MACRO bq_internal.utc_civil(v TIMESTAMPTZ) AS make_timestamp(epoch_us(v)),
    (v DATE) AS v, (v TIMESTAMP) AS v, (v TIME) AS v, (v INTERVAL) AS v, (v) AS v;
CREATE OR REPLACE MACRO bq_internal.local_civil(v TIMESTAMPTZ, zone VARCHAR) AS make_timestamp(bq_timezone_local(epoch_us(v), zone)),
    (v DATE, zone VARCHAR) AS v, (v TIMESTAMP, zone VARCHAR) AS v, (v TIME, zone VARCHAR) AS v,
    (v INTERVAL, zone VARCHAR) AS v, (v, zone) AS v;
CREATE OR REPLACE MACRO bq_internal.datetime_input(v TIMESTAMPTZ) AS v,
    (v TIMESTAMP) AS v, (v DATE) AS CAST(v AS TIMESTAMP), (v) AS CAST(v AS TIMESTAMP);
CREATE OR REPLACE MACRO bq_internal.checked_temporal(v) AS
    list_extract(list_transform([v], lambda t:
        CASE WHEN t < TIMESTAMP '0001-01-01' OR t > TIMESTAMP '9999-12-31 23:59:59.999999'
             THEN error('temporal overflow') ELSE t END), 1);
CREATE OR REPLACE MACRO bq_internal.trunc_civil(v, part, off) AS
    CASE WHEN off >= 0 THEN CAST(main."+"(date_trunc('week', main."-"(CAST(v AS DATE), to_days(off))), to_days(off)) AS TIMESTAMP)
         ELSE CAST(date_trunc(part, v) AS TIMESTAMP) END;
CREATE OR REPLACE MACRO bq_internal.temporal_trunc(v DATE, part VARCHAR, off INTEGER, zone VARCHAR) AS
    CAST(bq_internal.trunc_civil(CAST(v AS TIMESTAMP), part, off) AS DATE),
    (v TIMESTAMP, part VARCHAR, off INTEGER, zone VARCHAR) AS bq_internal.trunc_civil(v, part, off),
    (v TIMESTAMPTZ, part VARCHAR, off INTEGER, zone VARCHAR) AS
    list_extract(list_transform([struct_pack(us := epoch_us(v), zone := zone)], lambda q:
        list_extract(list_transform([bq_timezone_local(q.us, q.zone)], lambda local_us:
            list_extract(list_transform([epoch_us(bq_internal.trunc_civil(make_timestamp(local_us), part, off))], lambda trunc_us:
                CAST(CAST(make_timestamp(CASE WHEN lower(part) IN ('hour', 'minute')
                    THEN main."-"(q.us, main."-"(local_us, trunc_us))
                    ELSE bq_timezone_utc(trunc_us, q.zone) END) AS VARCHAR) || '+00' AS TIMESTAMPTZ)), 1)), 1)), 1);
CREATE OR REPLACE MACRO bq_internal.temporal_add(v TIMESTAMPTZ, i INTERVAL) AS
    CAST(CAST(bq_internal.checked_temporal(main."+"(make_timestamp(epoch_us(v)), i)) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (v TIMESTAMP, i INTERVAL) AS bq_internal.checked_temporal(main."+"(v, i)),
    (v DATE, i INTERVAL) AS CAST(bq_internal.checked_temporal(main."+"(v, i)) AS DATE),
    (v VARCHAR, i INTERVAL) AS CAST(bq_internal.checked_temporal(main."+"(CAST(v AS DATE), i)) AS DATE);
CREATE OR REPLACE MACRO bq_internal.temporal_sub(v TIMESTAMPTZ, i INTERVAL) AS
    CAST(CAST(bq_internal.checked_temporal(main."-"(make_timestamp(epoch_us(v)), i)) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (v TIMESTAMP, i INTERVAL) AS bq_internal.checked_temporal(main."-"(v, i)),
    (v DATE, i INTERVAL) AS CAST(bq_internal.checked_temporal(main."-"(v, i)) AS DATE),
    (v VARCHAR, i INTERVAL) AS CAST(bq_internal.checked_temporal(main."-"(CAST(v AS DATE), i)) AS DATE);
CREATE OR REPLACE MACRO bq_internal."+"(a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'add'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'add'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'add'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'add'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'add'),
    (a TINYINT, b TINYINT) AS main."+"(a, b),
    (a SMALLINT, b SMALLINT) AS main."+"(a, b),
    (a INTEGER, b INTEGER) AS main."+"(a, b),
    (a BIGINT, b BIGINT) AS main."+"(a, b),
    (a TIMESTAMPTZ, b INTERVAL) AS
    CAST(CAST(main."+"(make_timestamp(epoch_us(a)), b) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a INTERVAL, b TIMESTAMPTZ) AS
    CAST(CAST(main."+"(make_timestamp(epoch_us(b)), a) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a INTERVAL, b DATE) AS main."+"(b, a),
    (a INTERVAL, b TIMESTAMP) AS main."+"(b, a),
    (a DATE, b INTERVAL) AS main."+"(a, b),
    (a TIMESTAMP, b INTERVAL) AS main."+"(a, b),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."+"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN error('floating point overflow') ELSE main."+"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."+"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN error('floating point overflow') ELSE main."+"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, main."+"(v.x, v.y), false)), 1),
    (a) AS main."+"(a);
CREATE OR REPLACE MACRO bq_internal."-"(a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'subtract'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'subtract'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main."-"(bq_internal.big_scaled(a))),
    (a TINYINT, b TINYINT) AS main."-"(a, b),
    (a SMALLINT, b SMALLINT) AS main."-"(a, b),
    (a INTEGER, b INTEGER) AS main."-"(a, b),
    (a BIGINT, b BIGINT) AS main."-"(a, b),
    (a DATE, b DATE) AS main."-"(a, b) * INTERVAL 1 DAY,
    (a TIMESTAMP, b TIMESTAMP) AS main."-"(a, b),
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS main."-"(make_timestamp(epoch_us(a)), make_timestamp(epoch_us(b))),
    (a TIMESTAMPTZ, b INTERVAL) AS
    CAST(CAST(main."-"(make_timestamp(epoch_us(a)), b) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a DATE, b INTERVAL) AS main."-"(a, b),
    (a TIMESTAMP, b INTERVAL) AS main."-"(a, b),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."-"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN error('floating point overflow') ELSE main."-"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."-"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN error('floating point overflow') ELSE main."-"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, main."-"(v.x, v.y), false)), 1),
    (a) AS main."-"(a);

CREATE OR REPLACE MACRO bq_internal."*"
    (a BIGINT, b BIGINT) AS main."*"(a,b),
    (a DECIMAL(38,9), b BIGINT) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'multiply') AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'multiply') AS DECIMAL(38,9)),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'multiply') AS DECIMAL(38,9)),
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'multiply'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'multiply'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."*"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN error('floating point overflow') ELSE main."*"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."*"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN error('floating point overflow') ELSE main."*"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, main."*"(v.x, v.y), false)), 1);

CREATE OR REPLACE MACRO bq_internal.big_div
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'div'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'div'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'div'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'div'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'div'),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a DECIMAL(38,9), b BIGINT) AS CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a BIGINT, b BIGINT) AS CASE WHEN b = 0 THEN error('division by zero') ELSE main."//"(a,b) END,
    (a,b) AS CASE WHEN b = 0 THEN error('division by zero') ELSE CAST(trunc(main."/"(a,b)) AS BIGINT) END;

CREATE OR REPLACE MACRO bq_internal.safe_div
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'safe_div'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_div'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_div'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_div'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_div'),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS TRY_CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'safe_div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a DECIMAL(38,9), b BIGINT) AS TRY_CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'safe_div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS TRY_CAST((bq_big_arithmetic(CAST(a AS VARCHAR),CAST(b AS VARCHAR),'safe_div')).__bq_bignumeric AS DECIMAL(38,9)),
    (a BIGINT, b BIGINT) AS CASE WHEN b = 0 OR (a = -9223372036854775808 AND b = -1) THEN NULL ELSE main."//"(a,b) END,
    (a,b) AS CASE WHEN b = 0 THEN NULL ELSE TRY_CAST(trunc(main."/"(a,b)) AS BIGINT) END;

CREATE OR REPLACE MACRO bq_internal.big_mod
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'mod'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'mod'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'mod'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'mod'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'mod'),
    (a,b) AS CASE WHEN b = 0 THEN error('division by zero') ELSE main."%"(a,b) END;

CREATE OR REPLACE MACRO bq_internal.safe_add
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'safe_add'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_add'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_add'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_add'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_add'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."+"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN NULL ELSE main."+"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."+"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN NULL ELSE main."+"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, TRY(main."+"(v.x, v.y)), true)), 1);

CREATE OR REPLACE MACRO bq_internal.safe_subtract
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'safe_subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_subtract'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_subtract'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_subtract'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."-"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN NULL ELSE main."-"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."-"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN NULL ELSE main."-"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, TRY(main."-"(v.x, v.y)), true)), 1);

CREATE OR REPLACE MACRO bq_internal.safe_multiply
    (a DECIMAL(38,9), b BIGINT) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_multiply') AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_multiply') AS DECIMAL(38,9)),
    (a BIGINT, b BIGINT) AS TRY(main."*"(a,b)),
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_multiply') AS DECIMAL(38,9)),
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'safe_multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_multiply'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_multiply'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_multiply'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."*"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN NULL ELSE main."*"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."*"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN NULL ELSE main."*"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        bq_internal.checked_float(v.x, v.y, TRY(main."*"(v.x, v.y)), true)), 1);

CREATE OR REPLACE MACRO bq_internal.safe_divide
    (a DECIMAL(38,9), b BIGINT) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_divide') AS DECIMAL(38,9)),
    (a BIGINT, b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_divide') AS DECIMAL(38,9)),
    (a BIGINT, b BIGINT) AS CASE WHEN a IS NULL OR b IS NULL OR b = 0 THEN NULL ELSE main."/"(a,b) END,
    (a DECIMAL(38,9), b DECIMAL(38,9)) AS CAST(bq_numeric_arithmetic(CAST(a AS VARCHAR), CAST(b AS VARCHAR), 'safe_divide') AS DECIMAL(38,9)),
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(a.__bq_bignumeric,b.__bq_bignumeric,'safe_divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_divide'),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_divide'),
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_big_arithmetic(CAST(a AS VARCHAR),b.__bq_bignumeric,'safe_divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS bq_big_arithmetic(a.__bq_bignumeric,CAST(b AS VARCHAR),'safe_divide'),
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN NOT isfinite(main."/"(CAST(a.__bq_bignumeric AS DOUBLE), b)) AND isfinite(CAST(a.__bq_bignumeric AS DOUBLE)) AND isfinite(b) THEN NULL WHEN b = 0 THEN NULL ELSE main."/"(CAST(a.__bq_bignumeric AS DOUBLE), b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN NOT isfinite(main."/"(a, CAST(b.__bq_bignumeric AS DOUBLE))) AND isfinite(a) AND isfinite(CAST(b.__bq_bignumeric AS DOUBLE)) THEN NULL WHEN CAST(b.__bq_bignumeric AS DOUBLE) = 0 THEN NULL ELSE main."/"(a, CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a, b) AS list_extract(list_transform([struct_pack(x := a, y := b)], lambda v:
        CASE WHEN v.x IS NULL OR v.y IS NULL THEN NULL WHEN v.y = 0 THEN NULL
             ELSE bq_internal.checked_float(v.x, v.y, main."/"(v.x, v.y), true) END), 1);
CREATE OR REPLACE MACRO bq_internal.concat_one
    (a DECIMAL(38,9)) AS CASE WHEN a IS NULL THEN NULL ELSE rtrim(rtrim(CAST(a AS VARCHAR), '0'), '.') END,
    (a INTERVAL) AS bq_format_interval(a),
    (a STRUCT(__bq_bignumeric VARCHAR)) AS a.__bq_bignumeric,
    (a INTEGER) AS CASE WHEN a IS NULL THEN NULL ELSE concat(a) END,
    (a BIGINT) AS CASE WHEN a IS NULL THEN NULL ELSE concat(a) END,
    (a DOUBLE) AS CASE WHEN a IS NULL THEN NULL ELSE concat(a) END,
    (a VARCHAR) AS a,
    (a BLOB) AS a,
    (a) AS CASE WHEN a IS NULL THEN NULL ELSE concat(a) END;

CREATE OR REPLACE MACRO bq_internal.elementwise_transpose(a) AS
    list_extract(list_transform(
        [list_filter(a, lambda row: row IS NOT NULL)],
        lambda rows: CASE
            WHEN rows IS NULL OR len(rows) = 0 THEN NULL
            WHEN len(rows) > 10000000 / greatest(1, len(list_extract(rows, 1)))
                THEN error('Elementwise aggregate exceeds work limit')
            WHEN list_min(list_transform(rows, lambda row: len(row))) <>
                 list_max(list_transform(rows, lambda row: len(row)))
                THEN error('Unequal array lengths')
            ELSE list_transform(
                range(1, len(list_extract(rows, 1)) + 1),
                lambda i: list_transform(rows, lambda row: list_extract(row, i))
            )
        END
    ), 1);
CREATE OR REPLACE MACRO bq_internal.elem_sum_int_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem: CAST(list_sum(elem) AS BIGINT));
CREATE OR REPLACE MACRO bq_internal.elem_sum_int(a) AS bq_internal.elem_sum_int_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_int_distinct(a) AS bq_internal.elem_sum_int_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_uint_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem: CAST(list_sum(elem) AS UBIGINT));
CREATE OR REPLACE MACRO bq_internal.elem_sum_uint(a) AS bq_internal.elem_sum_uint_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_uint_distinct(a) AS bq_internal.elem_sum_uint_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_float_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem: CAST(list_sum(elem) AS DOUBLE));
CREATE OR REPLACE MACRO bq_internal.elem_sum_float(a) AS bq_internal.elem_sum_float_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_float_distinct(a) AS bq_internal.elem_sum_float_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_numeric_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem: CAST(list_sum(elem) AS DECIMAL(38,9)));
CREATE OR REPLACE MACRO bq_internal.elem_sum_numeric(a) AS bq_internal.elem_sum_numeric_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elem_sum_numeric_distinct(a) AS bq_internal.elem_sum_numeric_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elem_avg_float_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem: CAST(list_avg(elem) AS DOUBLE));
CREATE OR REPLACE MACRO bq_internal.elem_avg_float(a) AS bq_internal.elem_avg_float_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elem_avg_float_distinct(a) AS bq_internal.elem_avg_float_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elem_avg_numeric_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem:
        CAST((bq_internal.big_result(bq_big_average(CAST(list_sum(list_transform(elem, lambda value: bq_internal.big_scaled(value))) AS VARCHAR), CAST(len(list_filter(elem, lambda value: value IS NOT NULL)) AS BIGINT)))).__bq_bignumeric AS DECIMAL(38,9)));
CREATE OR REPLACE MACRO bq_internal.elem_sum_big_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem:
        bq_internal.big_result(list_sum(list_transform(elem, lambda value: bq_internal.big_scaled(value)))));
CREATE OR REPLACE MACRO bq_internal.elem_avg_big_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem:
        bq_internal.big_result(bq_big_average(CAST(list_sum(list_transform(elem, lambda value: bq_internal.big_scaled(value))) AS VARCHAR), CAST(len(list_filter(elem, lambda value: value IS NOT NULL)) AS BIGINT))));
CREATE OR REPLACE MACRO bq_internal.elem_sum_interval_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem:
        list_extract(list_transform([list_filter(elem, lambda value: value IS NOT NULL)], lambda vals:
            CASE WHEN len(vals) = 0 THEN NULL ELSE list_reduce(vals, lambda x, y: main."+"(x, y)) END), 1));
CREATE OR REPLACE MACRO bq_internal.elem_avg_interval_matrix(a) AS
    list_transform(bq_internal.elementwise_transpose(a), lambda elem:
        list_extract(list_transform([list_filter(elem, lambda value: value IS NOT NULL)], lambda vals:
            CASE WHEN len(vals) = 0 THEN NULL ELSE bq_internal."/"(list_reduce(vals, lambda x, y: main."+"(x, y)), CAST(len(vals) AS BIGINT)) END), 1));
CREATE OR REPLACE MACRO bq_internal.elementwise_sum
    (a INTEGER[]) AS bq_internal.elem_sum_int(a),
    (a BIGINT[]) AS bq_internal.elem_sum_int(a),
    (a UINTEGER[]) AS bq_internal.elem_sum_uint(a),
    (a UBIGINT[]) AS bq_internal.elem_sum_uint(a),
    (a FLOAT[]) AS bq_internal.elem_sum_float(a),
    (a DOUBLE[]) AS bq_internal.elem_sum_float(a),

    (a STRUCT(__bq_bignumeric VARCHAR)[]) AS bq_internal.elem_sum_big_matrix(list(a)),
    (a INTERVAL[]) AS bq_internal.elem_sum_interval_matrix(list(a)),
    (a DECIMAL(38,9)[]) AS bq_internal.elem_sum_numeric(a);
CREATE OR REPLACE MACRO bq_internal.elementwise_sum_distinct
    (a INTEGER[]) AS bq_internal.elem_sum_int_distinct(a),
    (a BIGINT[]) AS bq_internal.elem_sum_int_distinct(a),
    (a UINTEGER[]) AS bq_internal.elem_sum_uint_distinct(a),
    (a UBIGINT[]) AS bq_internal.elem_sum_uint_distinct(a),
    (a FLOAT[]) AS bq_internal.elem_sum_float_distinct(a),
    (a DOUBLE[]) AS bq_internal.elem_sum_float_distinct(a),

    (a STRUCT(__bq_bignumeric VARCHAR)[]) AS bq_internal.elem_sum_big_matrix(list(DISTINCT a)),
    (a INTERVAL[]) AS bq_internal.elem_sum_interval_matrix(list(DISTINCT a)),
    (a DECIMAL(38,9)[]) AS bq_internal.elem_sum_numeric_distinct(a);
CREATE OR REPLACE MACRO bq_internal.elementwise_sum_window
    (a INTEGER[], m INTEGER[][]) AS bq_internal.elem_sum_int_matrix(m),
    (a BIGINT[], m BIGINT[][]) AS bq_internal.elem_sum_int_matrix(m),
    (a UINTEGER[], m UINTEGER[][]) AS bq_internal.elem_sum_uint_matrix(m),
    (a UBIGINT[], m UBIGINT[][]) AS bq_internal.elem_sum_uint_matrix(m),
    (a FLOAT[], m FLOAT[][]) AS bq_internal.elem_sum_float_matrix(m),
    (a DOUBLE[], m DOUBLE[][]) AS bq_internal.elem_sum_float_matrix(m),

    (a STRUCT(__bq_bignumeric VARCHAR)[], m STRUCT(__bq_bignumeric VARCHAR)[][]) AS bq_internal.elem_sum_big_matrix(m),
    (a INTERVAL[], m INTERVAL[][]) AS bq_internal.elem_sum_interval_matrix(m),
    (a DECIMAL(38,9)[], m DECIMAL(38,9)[][]) AS bq_internal.elem_sum_numeric_matrix(m);
CREATE OR REPLACE MACRO bq_internal.elementwise_avg
    (a INTEGER[]) AS bq_internal.elem_avg_float(a),
    (a BIGINT[]) AS bq_internal.elem_avg_float(a),
    (a UINTEGER[]) AS bq_internal.elem_avg_float(a),
    (a UBIGINT[]) AS bq_internal.elem_avg_float(a),
    (a FLOAT[]) AS bq_internal.elem_avg_float(a),
    (a DOUBLE[]) AS bq_internal.elem_avg_float(a),

    (a STRUCT(__bq_bignumeric VARCHAR)[]) AS bq_internal.elem_avg_big_matrix(list(a)),
    (a INTERVAL[]) AS bq_internal.elem_avg_interval_matrix(list(a)),
    (a DECIMAL(38,9)[]) AS bq_internal.elem_avg_numeric_matrix(list(a));
CREATE OR REPLACE MACRO bq_internal.elementwise_avg_distinct
    (a INTEGER[]) AS bq_internal.elem_avg_float_distinct(a),
    (a BIGINT[]) AS bq_internal.elem_avg_float_distinct(a),
    (a UINTEGER[]) AS bq_internal.elem_avg_float_distinct(a),
    (a UBIGINT[]) AS bq_internal.elem_avg_float_distinct(a),
    (a FLOAT[]) AS bq_internal.elem_avg_float_distinct(a),
    (a DOUBLE[]) AS bq_internal.elem_avg_float_distinct(a),

    (a STRUCT(__bq_bignumeric VARCHAR)[]) AS bq_internal.elem_avg_big_matrix(list(DISTINCT a)),
    (a INTERVAL[]) AS bq_internal.elem_avg_interval_matrix(list(DISTINCT a)),
    (a DECIMAL(38,9)[]) AS bq_internal.elem_avg_numeric_matrix(list(DISTINCT a));
CREATE OR REPLACE MACRO bq_internal.elementwise_avg_window
    (a INTEGER[], m INTEGER[][]) AS bq_internal.elem_avg_float_matrix(m),
    (a BIGINT[], m BIGINT[][]) AS bq_internal.elem_avg_float_matrix(m),
    (a UINTEGER[], m UINTEGER[][]) AS bq_internal.elem_avg_float_matrix(m),
    (a UBIGINT[], m UBIGINT[][]) AS bq_internal.elem_avg_float_matrix(m),
    (a FLOAT[], m FLOAT[][]) AS bq_internal.elem_avg_float_matrix(m),
    (a DOUBLE[], m DOUBLE[][]) AS bq_internal.elem_avg_float_matrix(m),

    (a STRUCT(__bq_bignumeric VARCHAR)[], m STRUCT(__bq_bignumeric VARCHAR)[][]) AS bq_internal.elem_avg_big_matrix(m),
    (a INTERVAL[], m INTERVAL[][]) AS bq_internal.elem_avg_interval_matrix(m),
    (a DECIMAL(38,9)[], m DECIMAL(38,9)[][]) AS bq_internal.elem_avg_numeric_matrix(m);
CREATE OR REPLACE MACRO bq_internal.elementwise_having_values(a, k, maximum) AS
    list_extract(list_transform(
        [struct_pack(rows := list(struct_pack(value := a, key := k)),
                     extreme := CASE WHEN maximum THEN max(k) ELSE min(k) END)],
        lambda grouped: list_transform(
            list_filter(grouped.rows, lambda item: item.key = grouped.extreme),
            lambda item: item.value)
    ), 1);
CREATE OR REPLACE MACRO bq_internal.elementwise_sum_having
    (a INTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_sum_int_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a BIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_int_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a UINTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_sum_uint_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a UBIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_uint_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a FLOAT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a DOUBLE[], k, maximum BOOLEAN) AS bq_internal.elem_sum_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),

    (a STRUCT(__bq_bignumeric VARCHAR)[], k, maximum BOOLEAN) AS bq_internal.elem_sum_big_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a INTERVAL[], k, maximum BOOLEAN) AS bq_internal.elem_sum_interval_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a DECIMAL(38,9)[], k, maximum BOOLEAN) AS bq_internal.elem_sum_numeric_matrix(bq_internal.elementwise_having_values(a, k, maximum));
CREATE OR REPLACE MACRO bq_internal.elementwise_sum_having_distinct
    (a INTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_sum_int_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a BIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_int_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a UINTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_sum_uint_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a UBIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_uint_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a FLOAT[], k, maximum BOOLEAN) AS bq_internal.elem_sum_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a DOUBLE[], k, maximum BOOLEAN) AS bq_internal.elem_sum_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),

    (a STRUCT(__bq_bignumeric VARCHAR)[], k, maximum BOOLEAN) AS bq_internal.elem_sum_big_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a INTERVAL[], k, maximum BOOLEAN) AS bq_internal.elem_sum_interval_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a DECIMAL(38,9)[], k, maximum BOOLEAN) AS bq_internal.elem_sum_numeric_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum)));
CREATE OR REPLACE MACRO bq_internal.elementwise_avg_having
    (a INTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a BIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a UINTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a UBIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a FLOAT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a DOUBLE[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(bq_internal.elementwise_having_values(a, k, maximum)),

    (a STRUCT(__bq_bignumeric VARCHAR)[], k, maximum BOOLEAN) AS bq_internal.elem_avg_big_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a INTERVAL[], k, maximum BOOLEAN) AS bq_internal.elem_avg_interval_matrix(bq_internal.elementwise_having_values(a, k, maximum)),
    (a DECIMAL(38,9)[], k, maximum BOOLEAN) AS bq_internal.elem_avg_numeric_matrix(bq_internal.elementwise_having_values(a, k, maximum));
CREATE OR REPLACE MACRO bq_internal.elementwise_avg_having_distinct
    (a INTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a BIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a UINTEGER[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a UBIGINT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a FLOAT[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a DOUBLE[], k, maximum BOOLEAN) AS bq_internal.elem_avg_float_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),

    (a STRUCT(__bq_bignumeric VARCHAR)[], k, maximum BOOLEAN) AS bq_internal.elem_avg_big_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a INTERVAL[], k, maximum BOOLEAN) AS bq_internal.elem_avg_interval_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum))),
    (a DECIMAL(38,9)[], k, maximum BOOLEAN) AS bq_internal.elem_avg_numeric_matrix(list_distinct(bq_internal.elementwise_having_values(a, k, maximum)));
CREATE OR REPLACE MACRO bq_internal.bit_and_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_and(CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_and(a);
CREATE OR REPLACE MACRO bq_internal.bit_or_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_or(CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_or(a);
CREATE OR REPLACE MACRO bq_internal.bit_xor_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_xor(CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_xor(a);
CREATE OR REPLACE MACRO bq_internal.bit_and_distinct_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_and(DISTINCT CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_and(DISTINCT a);
CREATE OR REPLACE MACRO bq_internal.bit_or_distinct_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_or(DISTINCT CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_or(DISTINCT a);
CREATE OR REPLACE MACRO bq_internal.bit_xor_distinct_agg
    (a BLOB) AS from_hex(substr(hex(CAST(main.bit_xor(DISTINCT CAST('\x00'::BLOB || a AS BIT)) AS BLOB)), 3)),
    (a) AS main.bit_xor(DISTINCT a);

CREATE OR REPLACE MACRO bq_internal.lower_case
    (x BLOB) AS bq_bytes_ascii_case(x, false),
    (x VARCHAR) AS main.lower(x);
CREATE OR REPLACE MACRO bq_internal.upper_case
    (x BLOB) AS bq_bytes_ascii_case(x, true),
    (x VARCHAR) AS main.upper(x);
