CREATE OR REPLACE MACRO bq_internal.encode_vector(a, dims, encoding, safe) AS
  list_extract(list_transform([struct_pack(a := a, dims := dims, encoding := encoding)], lambda p:
    CASE WHEN p.a IS NULL THEN NULL
      WHEN typeof(p.a) <> 'FLOAT[]' THEN error('ENCODE_VECTOR requires ARRAY<FLOAT>')
      WHEN p.dims IS NOT NULL AND typeof(p.dims) NOT IN ('BIGINT', 'INTEGER') THEN error('VECTOR dimensions must be INT64')
      WHEN p.encoding IS NOT NULL AND upper(CAST(p.encoding AS VARCHAR)) <> 'FLOAT32'
        THEN CASE WHEN safe THEN NULL ELSE error('Unrecognized VECTOR encoding') END
      WHEN len(p.a) = 0 THEN CASE WHEN safe THEN NULL ELSE error('Vector input cannot be empty') END
      WHEN len(list_filter(p.a, lambda x: x IS NULL)) > 0 THEN CASE WHEN safe THEN NULL ELSE error('Vector input cannot contain NULL') END
      WHEN len(list_filter(p.a, lambda x: NOT isfinite(CAST(x AS DOUBLE)))) > 0 THEN CASE WHEN safe THEN NULL ELSE error('Vector input must be finite') END
      WHEN p.dims IS NOT NULL AND len(p.a) <> p.dims THEN CASE WHEN safe THEN NULL ELSE error('Input ARRAY does not have a matching array_length (' || CAST(len(p.a) AS VARCHAR) || ') with the dims (' || CAST(p.dims AS VARCHAR) || ')') END
      ELSE struct_pack(__bq_vector := list_transform(p.a, lambda x: CAST(x AS FLOAT))) END), 1);
CREATE OR REPLACE MACRO bq_internal.decode_vector(v) AS CAST(v.__bq_vector AS FLOAT[]);
CREATE OR REPLACE MACRO bq_internal.vector_dimension_count(v) AS len(v.__bq_vector);
CREATE OR REPLACE MACRO bq_internal.vector_encoding(v) AS CASE WHEN v IS NULL THEN NULL ELSE 'FLOAT32' END;
CREATE OR REPLACE MACRO bq_internal.vector_cast(v, dims, safe) AS
  list_extract(list_transform([v], lambda x:
    CASE WHEN x IS NULL THEN NULL WHEN dims IS NOT NULL AND len(x.__bq_vector) <> dims
      THEN CASE WHEN safe THEN NULL ELSE error('VECTOR(' || CAST(dims AS VARCHAR) || ') has dims ' || CAST(dims AS VARCHAR) || ' but got a vector with dims ' || CAST(len(x.__bq_vector) AS VARCHAR)) END ELSE x END), 1);
CREATE OR REPLACE MACRO bq_internal.vector_l1_norm(v) AS
  list_sum(list_transform(v.__bq_vector, lambda x: abs(CAST(x AS DOUBLE))));
CREATE OR REPLACE MACRO bq_internal.vector_l2_norm(v) AS
  sqrt(list_sum(list_transform(v.__bq_vector, lambda x: CAST(x AS DOUBLE) * CAST(x AS DOUBLE))));
