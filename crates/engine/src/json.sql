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
CREATE OR REPLACE MACRO bq_internal.json_kind(v) AS
    CASE json_type(v)
        WHEN 'VARCHAR' THEN 'string'
        WHEN 'BOOLEAN' THEN 'boolean'
        WHEN 'NULL' THEN 'null'
        WHEN 'OBJECT' THEN 'object'
        WHEN 'ARRAY' THEN 'array'
        WHEN 'BIGINT' THEN 'number'
        WHEN 'UBIGINT' THEN 'number'
        WHEN 'DOUBLE' THEN 'number'
    END;
CREATE OR REPLACE MACRO bq_internal.json_query_array(v JSON, p VARCHAR) AS
    CASE WHEN json_type(v, p) = 'ARRAY' THEN CAST(json_extract(v, p) AS JSON[]) END,
    (v VARCHAR, p VARCHAR) AS CASE WHEN json_valid(v) THEN
        CASE WHEN json_type(v, p) = 'ARRAY' THEN list_transform(CAST(json_extract(v, p) AS JSON[]), lambda item: CAST(item AS VARCHAR)) END
    END;
CREATE OR REPLACE MACRO bq_internal.json_value_array(v, p) AS
    CASE WHEN NOT json_valid(v) OR json_type(v,p) <> 'ARRAY' THEN NULL
    WHEN list_contains(list_transform(CAST(json_extract(v,p) AS JSON[]), lambda item: json_type(item) IN ('OBJECT','ARRAY')), true) THEN NULL
    WHEN list_contains(list_transform(CAST(json_extract(v,p) AS JSON[]), lambda item: item IS NULL OR json_type(item) = 'NULL'), true) THEN error('JSON_VALUE_ARRAY cannot return an array containing NULL')
    ELSE list_transform(CAST(json_extract(v,p) AS JSON[]), lambda item: json_extract_string(item,'$')) END;
CREATE OR REPLACE MACRO bq_internal.lax_bool(v) AS
    CASE WHEN json_type(v) = 'BOOLEAN' THEN CAST(json_extract_string(v,'$') AS BOOLEAN)
    WHEN json_type(v) IN ('BIGINT','UBIGINT','DOUBLE') THEN CAST(json_extract_string(v,'$') AS DOUBLE) <> 0
    WHEN json_type(v) = 'VARCHAR' AND lower(json_extract_string(v,'$')) IN ('true','false') THEN CAST(json_extract_string(v,'$') AS BOOLEAN)
    ELSE NULL END;
CREATE OR REPLACE MACRO bq_internal.lax_string(v) AS
    CASE WHEN json_type(v) IN ('VARCHAR','BIGINT','UBIGINT','DOUBLE','BOOLEAN') THEN json_extract_string(v,'$') ELSE NULL END;
CREATE OR REPLACE MACRO bq_internal.json_int64(v, safe := false) AS
    CASE WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND (
             json_type(v) IN ('BIGINT', 'UBIGINT') OR
             (json_type(v) = 'DOUBLE' AND trunc(TRY_CAST(v AS DOUBLE)) = TRY_CAST(v AS DOUBLE)))
             AND TRY_CAST(json_extract_string(v, '$') AS BIGINT) IS NOT NULL
             THEN TRY_CAST(json_extract_string(v, '$') AS BIGINT)
         WHEN NOT safe THEN error('invalid JSON conversion to INT64') END;
CREATE OR REPLACE MACRO bq_internal.json_bool(v, safe := false) AS
    CASE WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND json_type(v) = 'BOOLEAN' THEN CAST(json_extract_string(v, '$') AS BOOLEAN)
         WHEN NOT safe THEN error('invalid JSON conversion to BOOL') END;
CREATE OR REPLACE MACRO bq_internal.json_string(v, safe := false) AS
    CASE WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND json_type(v) = 'VARCHAR' THEN json_extract_string(v, '$')
         WHEN NOT safe THEN error('invalid JSON conversion to STRING') END;
