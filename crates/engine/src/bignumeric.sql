CREATE SCHEMA IF NOT EXISTS bq_internal;
CREATE OR REPLACE MACRO bq_internal.big_scaled(n STRUCT(__bq_bignumeric VARCHAR)) AS
    CAST(bq_big_scaled(n.__bq_bignumeric) AS BIGNUM),
    (n BIGINT) AS CAST(CAST(n AS VARCHAR) || repeat('0', 38) AS BIGNUM),
    (n DECIMAL(38,9)) AS CAST(replace(CAST(n AS VARCHAR), '.', '') || repeat('0', 29) AS BIGNUM);
CREATE OR REPLACE MACRO bq_internal.big_result(n) AS
    bq_big_result(CAST(n AS VARCHAR));
CREATE OR REPLACE MACRO bq_internal.big_cast
    (value STRUCT(__bq_bignumeric VARCHAR), safe, parse, numeric) AS value,
    (value, safe, parse, numeric) AS bq_internal.big_result(CAST(bq_big_cast(CAST(value AS VARCHAR), safe, parse, numeric) AS BIGNUM));

CREATE OR REPLACE MACRO bq_internal.unwrap_bignumeric
    (value STRUCT(__bq_bignumeric VARCHAR)) AS value.__bq_bignumeric,
    (value) AS value;
