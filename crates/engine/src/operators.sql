CREATE OR REPLACE MACRO bq_internal.subscript(a, i BIGINT) AS
    a[CASE WHEN i IS NULL OR a IS NULL THEN NULL
           WHEN typeof(a) = 'JSON' THEN IF(i < 0, NULL, i)
           WHEN i < 0 OR i >= len(a) THEN error('array index out of bounds')
           ELSE i + 1 END],
    (a, i VARCHAR) AS a[i];
CREATE OR REPLACE MACRO bq_internal.struct_tokens(a) AS
    list_filter(regexp_extract_all(CAST(to_json(a) AS VARCHAR), '"([^"\\]|\\.)*"[[:space:]]*:|"([^"\\]|\\.)*"|-?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?|true|false|null|[{}\[\]]'), lambda x: NOT ends_with(x, ':'));
CREATE OR REPLACE MACRO bq_internal.struct_eq(a, b) AS
    CASE WHEN len(bq_internal.struct_tokens(a)) != len(bq_internal.struct_tokens(b)) THEN error('incompatible struct types')
         WHEN list_contains(bq_internal.struct_tokens(a), '[') OR list_contains(bq_internal.struct_tokens(b), '[') THEN error('array fields cannot be compared')
         WHEN list_contains(list_transform(list_zip(bq_internal.struct_tokens(a), bq_internal.struct_tokens(b)), lambda x:
             x[1] != 'null' AND x[2] != 'null' AND CASE
                 WHEN (contains(x[1], '.') OR contains(x[2], '.') OR contains(lower(x[1]), 'e') OR contains(lower(x[2]), 'e'))
                      AND try_cast(x[1] AS DOUBLE) IS NOT NULL AND try_cast(x[2] AS DOUBLE) IS NOT NULL
                 THEN cast(x[1] AS DOUBLE) != cast(x[2] AS DOUBLE)
                 ELSE x[1] != x[2] END), true) THEN false
         WHEN list_contains(bq_internal.struct_tokens(a), 'null') OR list_contains(bq_internal.struct_tokens(b), 'null') THEN NULL
         ELSE true END;
CREATE OR REPLACE MACRO bq_internal.eq
    (a BIGINT, b BIGINT) AS a = b,
    (a BOOLEAN, b BOOLEAN) AS a = b,
    (a DATE, b DATE) AS a = b,
    (a TIMESTAMP, b TIMESTAMP) AS a = b,
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS a = b,
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a) = bq_internal.big_scaled(b),
    (a, b) AS
    CASE WHEN regexp_matches(typeof(a), '(^| )JSON($|,|\))') OR regexp_matches(typeof(b), '(^| )JSON($|,|\))')
         THEN error('JSON is not comparable')
         WHEN starts_with(typeof(a), 'STRUCT(') AND starts_with(typeof(b), 'STRUCT(')
         THEN CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE bq_internal.struct_eq(a, b) END
         ELSE a = b END;
CREATE OR REPLACE MACRO bq_internal.orderable
    (a STRUCT(__bq_bignumeric VARCHAR), b) AS bq_internal.big_scaled(a),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_scaled(a),
    (a, b) AS CASE WHEN typeof(a) = 'JSON' OR starts_with(typeof(a), 'STRUCT(') THEN error('type is not orderable') ELSE a END;
CREATE OR REPLACE MACRO bq_internal.lt(a,b) AS bq_internal.orderable(a,b) < bq_internal.orderable(b,a);
CREATE OR REPLACE MACRO bq_internal.le(a,b) AS bq_internal.orderable(a,b) <= bq_internal.orderable(b,a);
CREATE OR REPLACE MACRO bq_internal.gt(a,b) AS bq_internal.orderable(a,b) > bq_internal.orderable(b,a);
CREATE OR REPLACE MACRO bq_internal.ge(a,b) AS bq_internal.orderable(a,b) >= bq_internal.orderable(b,a);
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
CREATE OR REPLACE MACRO bq_internal."/"(a, b) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
         WHEN b = 0 THEN error('division by zero')
         ELSE main."/"(a, b) END;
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
         WHEN i < 0 OR i >= array_length(a) THEN error('array index out of bounds')
         ELSE main.list_extract(a, i + 1) END;
CREATE OR REPLACE MACRO bq_internal.array_ordinal(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL THEN NULL
         WHEN i < 1 OR i > array_length(a) THEN error('array index out of bounds')
         ELSE main.list_extract(a, i) END;
CREATE OR REPLACE MACRO bq_internal.array_safe_offset(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL OR i < 0 THEN NULL ELSE main.list_extract(a, i + 1) END;
CREATE OR REPLACE MACRO bq_internal.array_safe_ordinal(a, i) AS
    CASE WHEN a IS NULL OR i IS NULL OR i < 1 THEN NULL ELSE main.list_extract(a, i) END;
CREATE OR REPLACE MACRO bq_internal.json_subscript(a JSON, i BIGINT) AS
    CASE WHEN i < 0 THEN NULL ELSE main.json_extract(a, i) END,
    (a JSON, i VARCHAR) AS main.json_extract(a, i);
CREATE OR REPLACE MACRO bq_internal."+"(a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main."+"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_result(main."+"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main."+"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
    (a TINYINT, b TINYINT) AS main."+"(a, b),
    (a SMALLINT, b SMALLINT) AS main."+"(a, b),
    (a INTEGER, b INTEGER) AS main."+"(a, b),
    (a BIGINT, b BIGINT) AS main."+"(a, b),
    (a TIMESTAMPTZ, b INTERVAL) AS
    CAST(CAST(main."+"(make_timestamp(epoch_us(a)), b) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a DATE, b INTERVAL) AS main."+"(a, b),
    (a TIMESTAMP, b INTERVAL) AS main."+"(a, b),
    (a, b) AS main."+"(a, b),
    (a) AS main."+"(a);
CREATE OR REPLACE MACRO bq_internal."-"(a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main."-"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS bq_internal.big_result(main."-"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS bq_internal.big_result(main."-"(bq_internal.big_scaled(a), bq_internal.big_scaled(b))),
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
    (a, b) AS main."-"(a, b),
    (a) AS main."-"(a);
