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

CREATE OR REPLACE MACRO bq_internal.least_value
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) <= bq_internal.big_scaled(b) THEN a ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) <= bq_internal.big_scaled(b) THEN a ELSE bq_internal.big_cast(b,false,false,false) END,
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) <= bq_internal.big_scaled(b) THEN bq_internal.big_cast(a,false,false,false) ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) <= bq_internal.big_scaled(b) THEN a ELSE bq_internal.big_cast(b,false,false,false) END,
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) <= bq_internal.big_scaled(b) THEN bq_internal.big_cast(a,false,false,false) ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(b) THEN b ELSE main.least(CAST(a.__bq_bignumeric AS DOUBLE),b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(a) THEN a ELSE main.least(a,CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN (typeof(a) IN ('DOUBLE','FLOAT') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('DOUBLE','FLOAT') AND isnan(TRY_CAST(b AS DOUBLE))) THEN cast_to_type(CAST('NaN' AS DOUBLE), main.least(a,b)) ELSE main.least(a,b) END;
CREATE OR REPLACE MACRO bq_internal.greatest_value
    (a STRUCT(__bq_bignumeric VARCHAR), b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) >= bq_internal.big_scaled(b) THEN a ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b BIGINT) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) >= bq_internal.big_scaled(b) THEN a ELSE bq_internal.big_cast(b,false,false,false) END,
    (a BIGINT, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) >= bq_internal.big_scaled(b) THEN bq_internal.big_cast(a,false,false,false) ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b DECIMAL(38,9)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) >= bq_internal.big_scaled(b) THEN a ELSE bq_internal.big_cast(b,false,false,false) END,
    (a DECIMAL(38,9), b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN bq_internal.big_scaled(a) >= bq_internal.big_scaled(b) THEN bq_internal.big_cast(a,false,false,false) ELSE b END,
    (a STRUCT(__bq_bignumeric VARCHAR), b DOUBLE) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(b) THEN b ELSE main.greatest(CAST(a.__bq_bignumeric AS DOUBLE),b) END,
    (a DOUBLE, b STRUCT(__bq_bignumeric VARCHAR)) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN isnan(a) THEN a ELSE main.greatest(a,CAST(b.__bq_bignumeric AS DOUBLE)) END,
    (a,b) AS CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN (typeof(a) IN ('DOUBLE','FLOAT') AND isnan(TRY_CAST(a AS DOUBLE))) OR (typeof(b) IN ('DOUBLE','FLOAT') AND isnan(TRY_CAST(b AS DOUBLE))) THEN cast_to_type(CAST('NaN' AS DOUBLE), main.greatest(a,b)) ELSE main.greatest(a,b) END;
