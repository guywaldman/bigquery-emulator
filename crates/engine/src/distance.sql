CREATE OR REPLACE MACRO bq_internal.euclidean_distance
    (a DOUBLE[], b DOUBLE[]) AS bq_euclidean_distance(a, b),
    (a, b) AS bq_euclidean_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
CREATE OR REPLACE MACRO bq_internal.cosine_distance
    (a DOUBLE[], b DOUBLE[]) AS bq_cosine_distance(a, b),
    (a, b) AS bq_cosine_distance(
        list_transform(a, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))),
        list_transform(b, lambda v: struct_pack(dimension := struct_extract_at(v, 1), magnitude := struct_extract_at(v, 2))));
