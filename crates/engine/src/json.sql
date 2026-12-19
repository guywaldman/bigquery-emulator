CREATE OR REPLACE MACRO bq_internal.json_query(value JSON, path VARCHAR) AS json_extract(value, path),
    (value VARCHAR, path VARCHAR) AS CASE WHEN json_valid(value) THEN CASE WHEN json_type(value, path) = 'NULL' THEN NULL ELSE CAST(json_extract(value, path) AS VARCHAR) END ELSE NULL END;
CREATE OR REPLACE MACRO bq_internal.json_query_mode(value VARCHAR, path VARCHAR) AS
    CASE WHEN left(path, 1) <> '$' THEN bq_json_query_lax(value, path)
         ELSE CASE WHEN json_type(TRY_CAST(value AS JSON), path) = 'NULL' THEN NULL ELSE CAST(json_extract(TRY_CAST(value AS JSON), path) AS VARCHAR) END END,
    (value JSON, path VARCHAR) AS CASE WHEN left(path, 1) <> '$' THEN CAST(bq_json_query_lax(CAST(value AS VARCHAR), path) AS JSON) ELSE json_extract(value, path) END;
CREATE OR REPLACE MACRO bq_internal.json_value(value, path) AS
    list_extract(list_transform([struct_pack(v := value, p := path)], lambda x:
        CASE WHEN json_valid(x.v) THEN CASE WHEN json_type(x.v, x.p) IN ('OBJECT', 'ARRAY', 'NULL') THEN NULL ELSE json_extract_string(x.v, x.p) END ELSE NULL END), 1);
CREATE OR REPLACE MACRO bq_internal.lax_int64(v) AS
    CASE WHEN TRY(json_type(v)) = 'BOOLEAN' THEN CASE WHEN TRY(json_extract_string(v, '$')) = 'true' THEN 1 ELSE 0 END
    ELSE TRY_CAST(TRY(json_extract_string(v, '$')) AS BIGINT) END;
CREATE OR REPLACE MACRO bq_internal.lax_int32(v) AS
    CASE WHEN json_type(v) = 'BOOLEAN' THEN CASE WHEN json_extract_string(v, '$') = 'true' THEN 1::INTEGER ELSE 0::INTEGER END
    WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE', 'VARCHAR') THEN TRY_CAST(json_extract_string(v, '$') AS INTEGER) END;
CREATE OR REPLACE MACRO bq_internal.lax_uint32(v) AS
    CASE WHEN json_type(v) = 'BOOLEAN' THEN CASE WHEN json_extract_string(v, '$') = 'true' THEN 1::UINTEGER ELSE 0::UINTEGER END
    WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE', 'VARCHAR') THEN COALESCE(TRY_CAST(json_extract_string(v, '$') AS UINTEGER), CASE WHEN TRY_CAST(json_extract_string(v, '$') AS DOUBLE) > -0.5 AND TRY_CAST(json_extract_string(v, '$') AS DOUBLE) <= 0 THEN 0::UINTEGER END) END;
CREATE OR REPLACE MACRO bq_internal.lax_uint64(v) AS
    CASE WHEN json_type(v) = 'BOOLEAN' THEN CASE WHEN json_extract_string(v, '$') = 'true' THEN 1::UBIGINT ELSE 0::UBIGINT END
    WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE', 'VARCHAR') THEN COALESCE(TRY_CAST(json_extract_string(v, '$') AS UBIGINT), CASE WHEN TRY_CAST(json_extract_string(v, '$') AS DOUBLE) > -0.5 AND TRY_CAST(json_extract_string(v, '$') AS DOUBLE) <= 0 THEN 0::UBIGINT END) END;
CREATE OR REPLACE MACRO bq_internal.lax_float(v) AS
    CASE WHEN json_type(v) = 'VARCHAR' THEN TRY_CAST(json_extract_string(v, '$') AS FLOAT)
    WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE') AND isfinite(TRY_CAST(json_extract_string(v, '$') AS FLOAT)) THEN TRY_CAST(json_extract_string(v, '$') AS FLOAT) END;
CREATE OR REPLACE MACRO bq_internal.lax_double(v) AS
    CASE WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE', 'VARCHAR') THEN TRY_CAST(json_extract_string(v, '$') AS DOUBLE) END;
CREATE OR REPLACE MACRO bq_internal.lax_float64(v) AS
    CASE WHEN json_type(v) IN ('BIGINT', 'UBIGINT', 'DOUBLE') THEN TRY_CAST(json_extract_string(v, '$') AS DOUBLE)
         WHEN json_type(v) = 'VARCHAR' AND (lower(trim(json_extract_string(v, '$'))) IN ('nan', '+nan', '-nan', 'inf', '+inf', '-inf', 'infinity', '+infinity', '-infinity') OR bq_big_cast(json_extract_string(v, '$'), true, true, false) IS NOT NULL) THEN TRY_CAST(json_extract_string(v, '$') AS DOUBLE) END;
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
    CASE WHEN json_type(v, p) = 'ARRAY' THEN CAST(json_extract(CAST(json_extract(v, p) AS JSON), '$[*]') AS JSON[]) END,
    (v VARCHAR, p VARCHAR) AS CASE WHEN json_valid(v) THEN
        CASE WHEN json_type(v, p) = 'ARRAY' THEN list_transform(CAST(json_extract(CAST(json_extract(v, p) AS JSON), '$[*]') AS JSON[]), lambda item: CAST(item AS VARCHAR)) END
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
    CASE WHEN json_type(v) = 'DOUBLE' THEN bq_json_lax_number(CAST(v AS VARCHAR))
    WHEN json_type(v) IN ('VARCHAR','BIGINT','UBIGINT','BOOLEAN') THEN json_extract_string(v,'$') ELSE NULL END;
CREATE OR REPLACE MACRO bq_internal.json_int64(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('INT64 requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND (
             json_type(v) IN ('BIGINT', 'UBIGINT') OR
             (json_type(v) = 'DOUBLE' AND trunc(TRY_CAST(v AS DOUBLE)) = TRY_CAST(v AS DOUBLE)))
             AND TRY_CAST(json_extract_string(v, '$') AS BIGINT) IS NOT NULL
             THEN TRY_CAST(json_extract_string(v, '$') AS BIGINT)
         WHEN NOT safe AND typeof(v) = 'JSON' AND json_type(v) = 'DOUBLE'
              AND trunc(TRY_CAST(v AS DOUBLE)) <> TRY_CAST(v AS DOUBLE)
              THEN error('JSON number has a fractional part')
         WHEN NOT safe AND typeof(v) = 'JSON' AND json_type(v) NOT IN ('BIGINT', 'UBIGINT', 'DOUBLE')
              THEN error('JSON input is not an integer')
         WHEN NOT safe THEN error('JSON number is out of INT64 range') END;
CREATE OR REPLACE MACRO bq_internal.json_int32(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('INT32 requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN json_type(v) NOT IN ('BIGINT', 'UBIGINT', 'DOUBLE') THEN CASE WHEN NOT safe THEN error('JSON input is not an integer') END
         WHEN json_type(v) = 'DOUBLE' AND trunc(TRY_CAST(v AS DOUBLE)) <> TRY_CAST(v AS DOUBLE) THEN CASE WHEN NOT safe THEN error('JSON number has a fractional part') END
         WHEN TRY_CAST(json_extract_string(v, '$') AS INTEGER) IS NULL THEN CASE WHEN NOT safe THEN error('JSON number is out of INT32 range') END
         ELSE TRY_CAST(json_extract_string(v, '$') AS INTEGER) END;
CREATE OR REPLACE MACRO bq_internal.json_uint32(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('UINT32 requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN json_type(v) NOT IN ('BIGINT', 'UBIGINT', 'DOUBLE') THEN CASE WHEN NOT safe THEN error('JSON input is not an integer') END
         WHEN json_type(v) = 'DOUBLE' AND trunc(TRY_CAST(v AS DOUBLE)) <> TRY_CAST(v AS DOUBLE) THEN CASE WHEN NOT safe THEN error('JSON number has a fractional part') END
         WHEN json_type(v) = 'DOUBLE' AND TRY_CAST(v AS DOUBLE) = 0 THEN 0::UINTEGER
         WHEN TRY_CAST(json_extract_string(v, '$') AS UINTEGER) IS NULL THEN CASE WHEN NOT safe THEN error('JSON number is out of UINT32 range') END
         ELSE TRY_CAST(json_extract_string(v, '$') AS UINTEGER) END;
CREATE OR REPLACE MACRO bq_internal.json_uint64(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('UINT64 requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN json_type(v) NOT IN ('BIGINT', 'UBIGINT', 'DOUBLE') THEN CASE WHEN NOT safe THEN error('JSON input is not an integer') END
         WHEN json_type(v) = 'DOUBLE' AND trunc(TRY_CAST(v AS DOUBLE)) <> TRY_CAST(v AS DOUBLE) THEN CASE WHEN NOT safe THEN error('JSON number has a fractional part') END
         WHEN json_type(v) = 'DOUBLE' AND TRY_CAST(v AS DOUBLE) = 0 THEN 0::UBIGINT
         WHEN TRY_CAST(json_extract_string(v, '$') AS UBIGINT) IS NULL THEN CASE WHEN NOT safe THEN error('JSON number is out of UINT64 range') END
         ELSE TRY_CAST(json_extract_string(v, '$') AS UBIGINT) END;
CREATE OR REPLACE MACRO bq_internal.json_float(v, mode := 'round', safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('FLOAT requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN json_type(v) NOT IN ('BIGINT', 'UBIGINT', 'DOUBLE') THEN CASE WHEN NOT safe THEN error('JSON input is not a number') END
         WHEN NOT isfinite(TRY_CAST(json_extract_string(v, '$') AS FLOAT)) OR TRY_CAST(json_extract_string(v, '$') AS FLOAT) IS NULL THEN CASE WHEN NOT safe THEN error('JSON number is out of FLOAT range') END
         WHEN mode = 'exact' AND ((json_type(v) IN ('BIGINT', 'UBIGINT') AND TRY_CAST(json_extract_string(v, '$') AS HUGEINT) <> TRY_CAST(TRY_CAST(json_extract_string(v, '$') AS FLOAT) AS HUGEINT)) OR (json_type(v) = 'DOUBLE' AND TRY_CAST(json_extract_string(v, '$') AS DOUBLE) <> CAST(TRY_CAST(json_extract_string(v, '$') AS FLOAT) AS DOUBLE))) THEN CASE WHEN NOT safe THEN error('JSON number loses FLOAT precision') END
         ELSE TRY_CAST(json_extract_string(v, '$') AS FLOAT) END;
CREATE OR REPLACE MACRO bq_internal.json_bool(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('BOOL requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND json_type(v) = 'BOOLEAN' THEN CAST(json_extract_string(v, '$') AS BOOLEAN)
         WHEN NOT safe THEN error('JSON input is not a boolean') END;
CREATE OR REPLACE MACRO bq_internal.json_string(v, safe := false) AS
    CASE WHEN typeof(v) <> 'JSON' THEN error('STRING requires JSON')
         WHEN v IS NULL THEN NULL
         WHEN typeof(v) = 'JSON' AND json_type(v) = 'VARCHAR' THEN json_extract_string(v, '$')
         WHEN NOT safe THEN error('JSON input is not a string') END;
CREATE OR REPLACE MACRO bq_internal.string_function(v, safe) AS
    CASE WHEN typeof(v) IN ('TIMESTAMP', 'TIMESTAMP WITH TIME ZONE', 'TIME') THEN CAST(v AS VARCHAR)
         ELSE bq_internal.json_string(v, safe) END;
CREATE OR REPLACE MACRO bq_internal.format_to_string
    (v BLOB, fmt VARCHAR, zone VARCHAR) AS bq_bytes_to_string(v, fmt),
    (v DATE, fmt VARCHAR, zone VARCHAR) AS bq_format_civil_cast(CAST(v AS VARCHAR), fmt, 'DATE', zone),
    (v TIME, fmt VARCHAR, zone VARCHAR) AS bq_format_civil_cast(CAST(v AS VARCHAR), fmt, 'TIME', zone),
    (v TIMESTAMP, fmt VARCHAR, zone VARCHAR) AS bq_format_civil_cast(CAST(v AS VARCHAR), fmt, 'DATETIME', zone),
    (v TIMESTAMPTZ, fmt VARCHAR, zone VARCHAR) AS bq_format_civil_cast(CAST(v AS VARCHAR), fmt, 'TIMESTAMP', zone);

CREATE OR REPLACE MACRO bq_internal.to_json_value(v) AS
    list_extract(list_transform([v], lambda x:
        list_extract(list_transform([coalesce(to_json(x), CAST('null' AS JSON))], lambda j:
            CASE
                WHEN contains(typeof(x), '__bq_bignumeric') THEN
                    CAST(bq_parse_json(bq_json_validate_cast(
                        CASE WHEN contains(typeof(x), 'GEOMETRY') OR contains(typeof(x), 'BLOB') THEN
                            bq_json_special(CASE WHEN contains(typeof(x), 'DOUBLE') OR contains(typeof(x), 'FLOAT') THEN bq_json_quote_nonfinite(CAST(j AS VARCHAR)) ELSE CAST(j AS VARCHAR) END, typeof(x))
                        WHEN contains(typeof(x), 'DOUBLE') OR contains(typeof(x), 'FLOAT') THEN bq_json_quote_nonfinite(CAST(j AS VARCHAR))
                        ELSE CAST(j AS VARCHAR) END, typeof(x), false), 'exact', false) AS JSON)
                WHEN contains(typeof(x), 'GEOMETRY') OR contains(typeof(x), 'BLOB') THEN
                    CAST(bq_json_special(
                        CASE WHEN contains(typeof(x), 'DOUBLE') OR contains(typeof(x), 'FLOAT')
                            THEN bq_json_quote_nonfinite(CAST(j AS VARCHAR))
                            ELSE CAST(j AS VARCHAR) END,
                        typeof(x)) AS JSON)
                WHEN contains(typeof(x), 'DOUBLE') OR contains(typeof(x), 'FLOAT') THEN
                    CAST(bq_json_quote_nonfinite(CAST(j AS VARCHAR)) AS JSON)
                ELSE j
            END
        ), 1)
    ), 1);

CREATE OR REPLACE MACRO bq_internal.json_flatten(v) AS
    list_extract(list_transform([v], lambda x:
        CASE WHEN x IS NULL THEN NULL
             WHEN typeof(x) <> 'JSON' THEN error('JSON_FLATTEN requires JSON')
             ELSE list_transform(bq_json_flatten(CAST(x AS VARCHAR)), lambda j: CAST(j AS JSON))
        END
    ), 1);
