CREATE OR REPLACE MACRO bq_internal.map_from_array(a, safe := false) AS
    list_extract(list_transform([a], lambda x:
      CASE WHEN len(struct_keys(list_extract(x, 1))) <> 2 THEN error('MAP_FROM_ARRAY requires two-field structs')
           WHEN x IS NULL THEN NULL
           WHEN len(list_filter(x, lambda e: e IS NULL)) > 0 THEN CASE WHEN safe THEN NULL ELSE error('MAP_FROM_ARRAY element is NULL') END
           WHEN len(list_distinct(list_transform(x, lambda e: struct_pack(k := struct_extract_at(e, 1))))) <> len(x)
             THEN CASE WHEN safe THEN NULL ELSE error('Duplicate map key') END
           ELSE struct_pack(__bq_map := list_transform(x, lambda e:
             struct_pack(key := struct_extract_at(e, 1), value := struct_extract_at(e, 2)))) END), 1);
CREATE OR REPLACE MACRO bq_internal.map_matches(m, k) AS
    list_filter(m.__bq_map, lambda __bq_map_match: __bq_map_match.key IS NOT DISTINCT FROM k);
CREATE OR REPLACE MACRO bq_internal.map_get(m, k) AS
    list_extract(list_transform([struct_pack(m := m, k := k)], lambda x:
      list_extract(bq_internal.map_matches(x.m, x.k), 1).value), 1);
CREATE OR REPLACE MACRO bq_internal.map_get_default(m, k, d) AS
    list_extract(list_transform([struct_pack(m := m, k := k, d := d)], lambda x:
      CASE WHEN x.m IS NULL THEN NULL WHEN len(bq_internal.map_matches(x.m, x.k)) = 0 THEN x.d
           ELSE list_extract(bq_internal.map_matches(x.m, x.k), 1).value END), 1);
CREATE OR REPLACE MACRO bq_internal.map_contains_key(m, k) AS
    list_extract(list_transform([struct_pack(m := m, k := k)], lambda x:
      CASE WHEN x.m IS NULL THEN NULL ELSE len(bq_internal.map_matches(x.m, x.k)) > 0 END), 1);
CREATE OR REPLACE MACRO bq_internal.map_subscript(m, k, safe) AS
    list_extract(list_transform([struct_pack(m := m, k := k)], lambda x:
      CASE WHEN x.m IS NULL THEN NULL WHEN len(bq_internal.map_matches(x.m, x.k)) = 0
        THEN CASE WHEN safe THEN NULL ELSE error('Map key does not exist') END
        ELSE list_extract(bq_internal.map_matches(x.m, x.k), 1).value END), 1);
CREATE OR REPLACE MACRO bq_internal.map_cardinality(m) AS len(m.__bq_map);
CREATE OR REPLACE MACRO bq_internal.map_empty(m) AS len(m.__bq_map) = 0;
CREATE OR REPLACE MACRO bq_internal.map_entries_unsorted(m) AS m.__bq_map;
CREATE OR REPLACE MACRO bq_internal.map_keys_unsorted(m) AS list_transform(m.__bq_map, lambda e: e.key);
CREATE OR REPLACE MACRO bq_internal.map_values_unsorted(m) AS list_transform(m.__bq_map, lambda e: e.value);
CREATE OR REPLACE MACRO bq_internal.map_order_indices(a) AS
    list_grade_up(list_transform(a, lambda k: struct_pack(
      nonnull := k IS NOT NULL,
      notnan := NOT (typeof(k) IN ('FLOAT', 'DOUBLE') AND coalesce(isnan(TRY_CAST(k AS DOUBLE)), false)),
      val := k)), 'ASC', 'NULLS FIRST');
CREATE OR REPLACE MACRO bq_internal.map_entries_sorted(m) AS
    list_extract(list_transform([m], lambda x: list_select(x.__bq_map, bq_internal.map_order_indices(bq_internal.map_keys_unsorted(x)))), 1);
CREATE OR REPLACE MACRO bq_internal.map_keys_sorted(m) AS
    list_transform(bq_internal.map_entries_sorted(m), lambda e: e.key);
CREATE OR REPLACE MACRO bq_internal.map_values_sorted(m) AS
    list_extract(list_transform([m], lambda x: list_select(bq_internal.map_values_unsorted(x), bq_internal.map_order_indices(bq_internal.map_values_unsorted(x)))), 1);
CREATE OR REPLACE MACRO bq_internal.map_values_sorted_by_key(m) AS
    list_transform(bq_internal.map_entries_sorted(m), lambda e: e.value);
CREATE OR REPLACE MACRO bq_internal.map_modify(m, p, mode, safe := false) AS
    list_extract(list_transform([struct_pack(m := m, p := p)], lambda x:
      CASE WHEN x.m IS NULL THEN NULL
           WHEN len(list_distinct(list_transform(x.p, lambda e: struct_pack(k := e.key)))) <> len(x.p)
             THEN CASE WHEN safe THEN NULL ELSE error('Duplicate map key argument') END
           WHEN mode = 0 AND len(list_filter(x.p, lambda e: len(bq_internal.map_matches(x.m, e.key)) > 0)) > 0
             THEN CASE WHEN safe THEN NULL ELSE error('Map key already exists') END
           WHEN mode = 1 AND len(list_filter(x.p, lambda e: len(bq_internal.map_matches(x.m, e.key)) = 0)) > 0
             THEN CASE WHEN safe THEN NULL ELSE error('Map key does not exist') END
           ELSE struct_pack(__bq_map := list_concat(
             list_filter(x.m.__bq_map, lambda e: len(list_filter(x.p, lambda n: n.key IS NOT DISTINCT FROM e.key)) = 0), x.p)) END), 1);
CREATE OR REPLACE MACRO bq_internal.map_delete(m, keys) AS
    list_extract(list_transform([struct_pack(m := m, keys := keys)], lambda x:
      CASE WHEN x.m IS NULL THEN NULL ELSE struct_pack(__bq_map :=
        list_filter(x.m.__bq_map, lambda e: len(list_filter(x.keys, lambda k: k IS NOT DISTINCT FROM e.key)) = 0)) END), 1);
