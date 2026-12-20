CREATE OR REPLACE MACRO bq_internal.math_sqrt(x, safe) AS CASE WHEN NOT isnan(x::DOUBLE) AND x < 0 THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.sqrt(x) END;
CREATE OR REPLACE MACRO bq_internal.math_ln(x, safe) AS CASE WHEN NOT isnan(x::DOUBLE) AND x <= 0 THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.ln(x) END;
CREATE OR REPLACE MACRO bq_internal.math_log(x, safe) AS bq_internal.math_ln(x, safe),
    (x, b, safe) AS CASE WHEN x IS NULL OR b IS NULL THEN NULL WHEN (isinf(x::DOUBLE) AND x < 0) OR (isinf(b::DOUBLE) AND b > 0) THEN CAST('NaN' AS DOUBLE) WHEN (NOT isnan(x::DOUBLE) AND x <= 0) OR (NOT isnan(b::DOUBLE) AND (b <= 0 OR b = 1)) THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.log(b, x) END;
CREATE OR REPLACE MACRO bq_internal.math_acos(x, safe) AS CASE WHEN isinf(x::DOUBLE) THEN CAST('NaN' AS DOUBLE) WHEN NOT isnan(x::DOUBLE) AND (x < -1 OR x > 1) THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.acos(x) END;
CREATE OR REPLACE MACRO bq_internal.math_asin(x, safe) AS CASE WHEN isinf(x::DOUBLE) THEN CAST('NaN' AS DOUBLE) WHEN NOT isnan(x::DOUBLE) AND (x < -1 OR x > 1) THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.asin(x) END;
CREATE OR REPLACE MACRO bq_internal.math_acosh(x, safe) AS CASE WHEN NOT isnan(x::DOUBLE) AND x < 1 THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.acosh(x) END;
CREATE OR REPLACE MACRO bq_internal.math_atanh(x, safe) AS CASE WHEN NOT isnan(x::DOUBLE) AND (x <= -1 OR x >= 1) THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.atanh(x) END;
CREATE OR REPLACE MACRO bq_internal.math_exp(x, safe) AS CASE WHEN isfinite(x::DOUBLE) AND NOT isfinite(main.exp(x)) THEN CASE WHEN safe THEN NULL ELSE error('floating point overflow') END ELSE main.exp(x) END;
CREATE OR REPLACE MACRO bq_internal.math_sinh(x, safe) AS CASE WHEN isfinite(x::DOUBLE) AND NOT isfinite(main.sinh(x)) THEN CASE WHEN safe THEN NULL ELSE error('floating point overflow') END ELSE main.sinh(x) END;
CREATE OR REPLACE MACRO bq_internal.math_cosh(x, safe) AS CASE WHEN isfinite(x::DOUBLE) AND NOT isfinite(main.cosh(x)) THEN CASE WHEN safe THEN NULL ELSE error('floating point overflow') END ELSE main.cosh(x) END;
CREATE OR REPLACE MACRO bq_internal.math_pow(x, y, safe) AS CASE
    WHEN x IS NULL OR y IS NULL THEN NULL
    WHEN isfinite(x::DOUBLE) AND isfinite(y::DOUBLE) AND ((x = 0 AND y < 0) OR (x < 0 AND y <> trunc(y))) THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END
    WHEN isfinite(x::DOUBLE) AND isfinite(y::DOUBLE) AND NOT isfinite(main.pow(x, y)) THEN CASE WHEN safe THEN NULL ELSE error('floating point overflow') END
    ELSE main.pow(x, y) END;
CREATE OR REPLACE MACRO bq_internal.math_power(x, y, safe) AS bq_internal.math_pow(x, y, safe);
CREATE OR REPLACE MACRO bq_internal.math_log10(x, safe) AS CASE WHEN isinf(x::DOUBLE) AND x < 0 THEN CAST('NaN' AS DOUBLE) WHEN NOT isnan(x::DOUBLE) AND x <= 0 THEN CASE WHEN safe THEN NULL ELSE error('math domain error') END ELSE main.log10(x) END;

CREATE OR REPLACE MACRO bq_internal.math_sin(x, safe) AS CASE WHEN isinf(x::DOUBLE) THEN CAST('NaN' AS DOUBLE) ELSE main.sin(x) END;
CREATE OR REPLACE MACRO bq_internal.math_cos(x, safe) AS CASE WHEN isinf(x::DOUBLE) THEN CAST('NaN' AS DOUBLE) ELSE main.cos(x) END;
CREATE OR REPLACE MACRO bq_internal.math_tan(x, safe) AS CASE WHEN isinf(x::DOUBLE) THEN CAST('NaN' AS DOUBLE) ELSE main.tan(x) END;

CREATE OR REPLACE MACRO bq_internal.math_radians
    (n BIGINT, safe) AS main.radians(n),
    (n STRUCT(__bq_bignumeric VARCHAR), safe) AS CASE WHEN safe THEN TRY(bq_big_result(bq_numeric_angle(n.__bq_bignumeric, false, false))) ELSE bq_big_result(bq_numeric_angle(n.__bq_bignumeric, false, false)) END,
    (n DECIMAL(38,9), safe) AS CASE WHEN safe THEN TRY(CAST((bq_big_result(bq_numeric_angle(CAST(n AS VARCHAR), false, true))).__bq_bignumeric AS DECIMAL(38,9))) ELSE CAST((bq_big_result(bq_numeric_angle(CAST(n AS VARCHAR), false, true))).__bq_bignumeric AS DECIMAL(38,9)) END,
    (n, safe) AS main.radians(n);
CREATE OR REPLACE MACRO bq_internal.math_degrees
    (n BIGINT, safe) AS main.degrees(n),
    (n STRUCT(__bq_bignumeric VARCHAR), safe) AS CASE WHEN safe THEN TRY(bq_big_result(bq_numeric_angle(n.__bq_bignumeric, true, false))) ELSE bq_big_result(bq_numeric_angle(n.__bq_bignumeric, true, false)) END,
    (n DECIMAL(38,9), safe) AS CASE WHEN safe THEN TRY(CAST((bq_big_result(bq_numeric_angle(CAST(n AS VARCHAR), true, true))).__bq_bignumeric AS DECIMAL(38,9))) ELSE CAST((bq_big_result(bq_numeric_angle(CAST(n AS VARCHAR), true, true))).__bq_bignumeric AS DECIMAL(38,9)) END,
    (n, safe) AS main.degrees(n);
