CREATE SCHEMA IF NOT EXISTS bq_internal;
CREATE OR REPLACE MACRO bq_internal.big_scaled(n STRUCT(__bq_bignumeric VARCHAR)) AS
    CAST(CASE WHEN starts_with(n.__bq_bignumeric, '-') THEN '-' ELSE '' END ||
        coalesce(nullif(split_part(ltrim(n.__bq_bignumeric, '+-'), '.', 1), ''), '0') ||
        rpad(split_part(n.__bq_bignumeric, '.', 2), 38, '0') AS BIGNUM),
    (n BIGINT) AS CAST(CAST(n AS VARCHAR) || repeat('0', 38) AS BIGNUM);
CREATE OR REPLACE MACRO bq_internal.big_digits(n) AS
    repeat('0', greatest(39 - length(ltrim(CAST(n AS VARCHAR), '-')), 0)) || ltrim(CAST(n AS VARCHAR), '-');
CREATE OR REPLACE MACRO bq_internal.big_result(n) AS
    CASE WHEN n IS NULL THEN NULL
         WHEN n > '57896044618658097711785492504343953926634992332820282019728792003956564819967'::BIGNUM
           OR n < '-57896044618658097711785492504343953926634992332820282019728792003956564819968'::BIGNUM
         THEN error('BIGNUMERIC overflow')
         ELSE struct_pack(__bq_bignumeric :=
             CASE WHEN n < '0'::BIGNUM THEN '-' ELSE '' END ||
             rtrim(rtrim(left(bq_internal.big_digits(n), -38) || '.' || right(bq_internal.big_digits(n), 38), '0'), '.')) END;
