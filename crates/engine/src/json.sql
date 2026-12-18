CREATE OR REPLACE MACRO bq_internal.json_query(value JSON, path VARCHAR) AS json_extract(value, path),
    (value VARCHAR, path VARCHAR) AS CASE WHEN json_valid(value) THEN CASE WHEN json_type(value, path) = 'NULL' THEN NULL ELSE CAST(json_extract(value, path) AS VARCHAR) END ELSE NULL END;
CREATE OR REPLACE MACRO bq_internal.json_value(value, path) AS (
    SELECT CASE WHEN json_valid(v) THEN CASE WHEN json_type(v, p) IN ('OBJECT', 'ARRAY', 'NULL') THEN NULL ELSE json_extract_string(v, p) END ELSE NULL END
    FROM (SELECT value AS v, path AS p)
);
CREATE OR REPLACE MACRO bq_internal.lax_int64(value) AS (
    SELECT CASE WHEN TRY(json_type(v)) = 'BOOLEAN' THEN CASE WHEN TRY(json_extract_string(v, '$')) = 'true' THEN 1 ELSE 0 END ELSE TRY_CAST(TRY(json_extract_string(v, '$')) AS BIGINT) END
    FROM (SELECT value AS v)
);
