CREATE SCHEMA IF NOT EXISTS bq_internal;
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
CREATE OR REPLACE MACRO bq_internal."+"(a TIMESTAMPTZ, b INTERVAL) AS
    CAST(CAST(main."+"(make_timestamp(epoch_us(a)), b) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a DATE, b INTERVAL) AS main."+"(a, b),
    (a TIMESTAMP, b INTERVAL) AS main."+"(a, b),
    (a, b) AS main."+"(a, b),
    (a) AS main."+"(a);
CREATE OR REPLACE MACRO bq_internal."-"(a DATE, b DATE) AS main."-"(a, b) * INTERVAL 1 DAY,
    (a TIMESTAMP, b TIMESTAMP) AS main."-"(a, b),
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS main."-"(make_timestamp(epoch_us(a)), make_timestamp(epoch_us(b))),
    (a TIMESTAMPTZ, b INTERVAL) AS
    CAST(CAST(main."-"(make_timestamp(epoch_us(a)), b) AS VARCHAR) || '+00' AS TIMESTAMPTZ),
    (a DATE, b INTERVAL) AS main."-"(a, b),
    (a TIMESTAMP, b INTERVAL) AS main."-"(a, b),
    (a, b) AS main."-"(a, b),
    (a) AS main."-"(a);
