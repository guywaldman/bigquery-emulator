CREATE OR REPLACE MACRO bq_internal.euclidean_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_euclidean_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)),
        list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a DOUBLE[], b DOUBLE[]) AS bq_euclidean_distance(a, b),
    (a, b) AS bq_euclidean_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
CREATE OR REPLACE MACRO bq_internal.cosine_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_cosine_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)),
        list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a DOUBLE[], b DOUBLE[]) AS bq_cosine_distance(a, b),
    (a, b) AS bq_cosine_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
CREATE OR REPLACE MACRO bq_internal.safe_euclidean_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_safe_euclidean_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a DOUBLE[], b DOUBLE[]) AS bq_safe_euclidean_distance(a, b),
    (a, b) AS bq_safe_euclidean_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
CREATE OR REPLACE MACRO bq_internal.safe_cosine_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_safe_cosine_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a DOUBLE[], b DOUBLE[]) AS bq_safe_cosine_distance(a, b),
    (a, b) AS bq_safe_cosine_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
CREATE OR REPLACE MACRO bq_internal.dot_product
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_dot_product(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a, b) AS CASE WHEN typeof(a) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') AND typeof(b) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') THEN bq_dot_product(list_transform(a, lambda x: CAST(x AS DOUBLE)), list_transform(b, lambda x: CAST(x AS DOUBLE))) ELSE error('vector elements must be numeric') END;
CREATE OR REPLACE MACRO bq_internal.manhattan_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_manhattan_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a, b) AS CASE WHEN typeof(a) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') AND typeof(b) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') THEN bq_manhattan_distance(list_transform(a, lambda x: CAST(x AS DOUBLE)), list_transform(b, lambda x: CAST(x AS DOUBLE))) ELSE error('vector elements must be numeric') END;
CREATE OR REPLACE MACRO bq_internal.safe_dot_product
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_safe_dot_product(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a, b) AS CASE WHEN typeof(a) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') AND typeof(b) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') THEN bq_safe_dot_product(list_transform(a, lambda x: CAST(x AS DOUBLE)), list_transform(b, lambda x: CAST(x AS DOUBLE))) ELSE error('vector elements must be numeric') END;
CREATE OR REPLACE MACRO bq_internal.safe_manhattan_distance
    (a STRUCT(__bq_vector FLOAT[]), b STRUCT(__bq_vector FLOAT[])) AS bq_safe_manhattan_distance(
        list_transform(a.__bq_vector, lambda x: CAST(x AS DOUBLE)), list_transform(b.__bq_vector, lambda x: CAST(x AS DOUBLE))),
    (a, b) AS CASE WHEN typeof(a) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') AND typeof(b) IN ('TINYINT[]', 'SMALLINT[]', 'INTEGER[]', 'BIGINT[]', 'FLOAT[]', 'DOUBLE[]', '"NULL"[]', '"NULL"') THEN bq_safe_manhattan_distance(list_transform(a, lambda x: CAST(x AS DOUBLE)), list_transform(b, lambda x: CAST(x AS DOUBLE))) ELSE error('vector elements must be numeric') END;
