CREATE OR REPLACE MACRO bq_internal.range_start(r) AS r.__bq_range_start;
CREATE OR REPLACE MACRO bq_internal.range_construct(a, b) AS
    CASE WHEN a IS NOT NULL AND b IS NOT NULL AND a >= b THEN error('Invalid range bounds')
         ELSE struct_pack(__bq_range_start := a, __bq_range_end := b) END;
CREATE OR REPLACE MACRO bq_internal.make_range
    (a DATE, b DATE) AS bq_internal.range_construct(a, b),
    (a TIMESTAMP, b TIMESTAMP) AS bq_internal.range_construct(a, b),
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS bq_internal.range_construct(a, b);
CREATE OR REPLACE MACRO bq_internal.range_end(r) AS r.__bq_range_end;
CREATE OR REPLACE MACRO bq_internal.range_contains_value(r, v) AS
    CASE WHEN r IS NULL OR v IS NULL THEN NULL ELSE
        (r.__bq_range_start IS NULL OR r.__bq_range_start <= v) AND
        (r.__bq_range_end IS NULL OR v < r.__bq_range_end) END;
CREATE OR REPLACE MACRO bq_internal.range_contains_range(r, v) AS
    CASE WHEN r IS NULL OR v IS NULL THEN NULL ELSE
        (r.__bq_range_start IS NULL OR (v.__bq_range_start IS NOT NULL AND r.__bq_range_start <= v.__bq_range_start)) AND
        (r.__bq_range_end IS NULL OR (v.__bq_range_end IS NOT NULL AND v.__bq_range_end <= r.__bq_range_end)) END;
CREATE OR REPLACE MACRO bq_internal.range_overlaps(a, b) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL ELSE
        (a.__bq_range_end IS NULL OR b.__bq_range_start IS NULL OR b.__bq_range_start < a.__bq_range_end) AND
        (b.__bq_range_end IS NULL OR a.__bq_range_start IS NULL OR a.__bq_range_start < b.__bq_range_end) END;
CREATE OR REPLACE MACRO bq_internal.range_intersect(a, b) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
         WHEN typeof(a) <> typeof(b) THEN error('range element types must match')
         WHEN NOT bq_internal.range_overlaps(a, b) THEN error('ranges do not overlap')
         ELSE struct_pack(
             __bq_range_start := CASE WHEN a.__bq_range_start IS NULL THEN b.__bq_range_start
                                      WHEN b.__bq_range_start IS NULL THEN a.__bq_range_start
                                      ELSE greatest(a.__bq_range_start, b.__bq_range_start) END,
             __bq_range_end := CASE WHEN a.__bq_range_end IS NULL THEN b.__bq_range_end
                                    WHEN b.__bq_range_end IS NULL THEN a.__bq_range_end
                                    ELSE least(a.__bq_range_end, b.__bq_range_end) END) END;
CREATE OR REPLACE MACRO bq_internal.range_contains
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE), v DATE) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE), v STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS bq_internal.range_contains_range(r, v),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), v TIMESTAMP) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), v STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS bq_internal.range_contains_range(r, v),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), v TIMESTAMPTZ) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), v STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS bq_internal.range_contains_range(r, v);
