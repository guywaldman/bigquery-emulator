CREATE OR REPLACE MACRO bq_internal.range_start
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CAST(r.__bq_range_start AS DATE),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CAST(r.__bq_range_start AS TIMESTAMP),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CAST(r.__bq_range_start AS TIMESTAMPTZ);
CREATE OR REPLACE MACRO bq_internal.range_construct(a, b) AS
    CASE WHEN a IS NOT NULL AND b IS NOT NULL AND a >= b THEN error('Invalid range bounds')
         ELSE struct_pack(__bq_range_start := a, __bq_range_end := b) END;
CREATE OR REPLACE MACRO bq_internal.make_range
    (a DATE, b DATE) AS bq_internal.range_construct(a, b),
    (a TIMESTAMP, b TIMESTAMP) AS bq_internal.range_construct(a, b),
    (a TIMESTAMPTZ, b TIMESTAMPTZ) AS bq_internal.range_construct(a, b);
CREATE OR REPLACE MACRO bq_internal.range_end
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS CAST(r.__bq_range_end AS DATE),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS CAST(r.__bq_range_end AS TIMESTAMP),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS CAST(r.__bq_range_end AS TIMESTAMPTZ);
CREATE OR REPLACE MACRO bq_internal.range_is_start_unbounded(r) AS
    CASE WHEN r IS NULL THEN NULL ELSE r.__bq_range_start IS NULL END;
CREATE OR REPLACE MACRO bq_internal.range_is_end_unbounded(r) AS
    CASE WHEN r IS NULL THEN NULL ELSE r.__bq_range_end IS NULL END;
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
CREATE OR REPLACE MACRO bq_internal.range_intersect(a, b, safe := false) AS
    CASE WHEN a IS NULL OR b IS NULL THEN NULL
         WHEN typeof(a) <> typeof(b) THEN error('range element types must match')
         WHEN NOT bq_internal.range_overlaps(a, b) THEN CASE WHEN safe THEN NULL ELSE error('ranges do not overlap') END
         ELSE struct_pack(
             __bq_range_start := CASE WHEN a.__bq_range_start IS NULL THEN b.__bq_range_start
                                      WHEN b.__bq_range_start IS NULL THEN a.__bq_range_start
                                      ELSE greatest(a.__bq_range_start, b.__bq_range_start) END,
             __bq_range_end := CASE WHEN a.__bq_range_end IS NULL THEN b.__bq_range_end
                                    WHEN b.__bq_range_end IS NULL THEN a.__bq_range_end
                                    ELSE least(a.__bq_range_end, b.__bq_range_end) END) END;
CREATE OR REPLACE MACRO bq_internal.month_bucket(v, width INTERVAL, origin) AS
    list_extract(list_transform([struct_pack(
        v := v, origin := origin,
        months := date_part('year', width) * 12 + date_part('month', width),
        n := CAST(floor(date_diff('month', origin, v) /
             (date_part('year', width) * 12 + date_part('month', width))) AS BIGINT)
    )], lambda q: cast_to_type(
        CASE WHEN main."+"(q.origin, to_months(CAST(q.n * q.months AS BIGINT))) > q.v
             THEN main."+"(q.origin, to_months(CAST((q.n - 1) * q.months AS BIGINT)))
             ELSE main."+"(q.origin, to_months(CAST(q.n * q.months AS BIGINT))) END, q.v)), 1);
CREATE OR REPLACE MACRO bq_internal.date_bucket(v DATE, width INTERVAL, origin DATE := DATE '1950-01-01') AS
    CASE WHEN v IS NULL OR width IS NULL OR origin IS NULL THEN NULL
         WHEN width <= INTERVAL '0' SECOND THEN error('bucket width must be positive')
         WHEN date_part('hour', width) <> 0 OR date_part('minute', width) <> 0 OR date_part('microsecond', width) <> 0 THEN error('invalid DATE bucket width')
         WHEN date_part('year', width) <> 0 OR date_part('month', width) <> 0 THEN
             CASE WHEN date_part('day', width) <> 0 THEN error('invalid DATE bucket width')
                  ELSE bq_internal.month_bucket(v, width, origin) END
         ELSE time_bucket(width, v, origin) END;
CREATE OR REPLACE MACRO bq_internal.datetime_bucket(v TIMESTAMP, width INTERVAL, origin TIMESTAMP := TIMESTAMP '1950-01-01 00:00:00') AS
    CASE WHEN v IS NULL OR width IS NULL OR origin IS NULL THEN NULL
         WHEN width <= INTERVAL '0' SECOND THEN error('bucket width must be positive')
         WHEN date_part('year', width) <> 0 OR date_part('month', width) <> 0 THEN
             CASE WHEN date_part('day', width) <> 0 OR date_part('hour', width) <> 0 OR date_part('minute', width) <> 0 OR date_part('microsecond', width) <> 0
                  THEN error('invalid DATETIME bucket width')
                  ELSE bq_internal.month_bucket(v, width, origin) END
         ELSE time_bucket(width, v, origin) END;
CREATE OR REPLACE MACRO bq_internal.timestamp_bucket(v TIMESTAMPTZ, width INTERVAL, origin TIMESTAMPTZ := TIMESTAMPTZ '1950-01-01 00:00:00+00') AS
    CASE WHEN v IS NULL OR width IS NULL OR origin IS NULL THEN NULL
         WHEN width <= INTERVAL '0' SECOND THEN error('bucket width must be positive')
         WHEN date_part('year', width) <> 0 OR date_part('month', width) <> 0 THEN error('invalid TIMESTAMP bucket width')
         ELSE CAST(time_bucket(width, CAST(v AS TIMESTAMP), CAST(origin AS TIMESTAMP)) AS TIMESTAMPTZ) END;
CREATE OR REPLACE MACRO bq_internal.generate_range_array(r, width INTERVAL, partial := true) AS
    list_extract(list_transform([struct_pack(r := r, width := width, partial := partial,
        months := date_part('year', width) * 12 + date_part('month', width),
        days := date_part('day', width),
        micros := date_part('hour', width) * 3600000000 + date_part('minute', width) * 60000000 + date_part('microsecond', width))], lambda q:
    CASE WHEN q.r IS NULL OR q.width IS NULL OR q.partial IS NULL THEN NULL
        WHEN q.r.__bq_range_start IS NULL OR q.r.__bq_range_end IS NULL THEN error('range bounds must be finite')
        WHEN q.months < 0 OR q.days < 0 OR q.micros < 0 OR (q.months = 0 AND q.days = 0 AND q.micros = 0)
             OR ((q.months <> 0)::INTEGER + (q.days <> 0)::INTEGER + (q.micros <> 0)::INTEGER) <> 1
             THEN error('invalid range step')
        WHEN typeof(q.r.__bq_range_start) = 'DATE' AND q.micros <> 0 THEN error('invalid DATE range step')
        WHEN typeof(q.r.__bq_range_start) = 'TIMESTAMP WITH TIME ZONE' AND q.months <> 0 THEN error('invalid TIMESTAMP range step')
        WHEN date_diff('microsecond', CAST(q.r.__bq_range_start AS TIMESTAMP), CAST(q.r.__bq_range_end AS TIMESTAMP)) // (q.months * 2419200000000 + q.days * 86400000000 + q.micros) > 1000000
             THEN error('range array exceeds limit')
        ELSE list_transform(
            list_filter(generate_series(CAST(q.r.__bq_range_start AS TIMESTAMP), CAST(q.r.__bq_range_end AS TIMESTAMP), q.width), lambda x:
                x < CAST(q.r.__bq_range_end AS TIMESTAMP) AND (q.partial OR main."+"(x, q.width) <= CAST(q.r.__bq_range_end AS TIMESTAMP))),
            lambda x: struct_pack(
                __bq_range_start := cast_to_type(x, q.r.__bq_range_start),
                __bq_range_end := least(cast_to_type(main."+"(x, q.width), q.r.__bq_range_end), q.r.__bq_range_end))) END), 1);
CREATE OR REPLACE MACRO bq_internal.range_contains
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE), v DATE) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start DATE, __bq_range_end DATE), v STRUCT(__bq_range_start DATE, __bq_range_end DATE)) AS bq_internal.range_contains_range(r, v),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), v TIMESTAMP) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP), v STRUCT(__bq_range_start TIMESTAMP, __bq_range_end TIMESTAMP)) AS bq_internal.range_contains_range(r, v),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), v TIMESTAMPTZ) AS bq_internal.range_contains_value(r, v),
    (r STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ), v STRUCT(__bq_range_start TIMESTAMPTZ, __bq_range_end TIMESTAMPTZ)) AS bq_internal.range_contains_range(r, v);
