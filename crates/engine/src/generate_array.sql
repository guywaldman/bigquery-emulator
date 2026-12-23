CREATE OR REPLACE MACRO bq_internal.generate_array_integer(a, b, step) AS bq_generate_integer_array(CAST(a AS BIGINT), CAST(b AS BIGINT), CAST(step AS BIGINT));
CREATE OR REPLACE MACRO bq_internal.generate_array_float(a, b, step) AS bq_generate_float_array(CAST(a AS DOUBLE), CAST(b AS DOUBLE), CAST(step AS DOUBLE));
CREATE OR REPLACE MACRO bq_internal.generate_array_numeric(a, b, step) AS
    list_transform(bq_generate_decimal_array(a, b, step), lambda value: CAST((bq_internal.big_result(value)).__bq_bignumeric AS DECIMAL(38,9)));
CREATE OR REPLACE MACRO bq_internal.generate_array_big(a, b, step) AS
    list_transform(bq_generate_decimal_array(a, b, step), lambda value: bq_internal.big_result(value));
