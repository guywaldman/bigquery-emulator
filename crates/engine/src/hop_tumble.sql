CREATE OR REPLACE MACRO bq_internal.tvf_interval_us(v) AS
    main."+"(main."+"(main."+"(
      main."*"(CAST(date_part('day', v) AS HUGEINT), 86400000000),
      main."*"(CAST(date_part('hour', v) AS HUGEINT), 3600000000)),
      main."*"(CAST(date_part('minute', v) AS HUGEINT), 60000000)),
      CAST(date_part('microsecond', v) AS HUGEINT));
CREATE OR REPLACE MACRO bq_internal.tvf_window_count(w, s, o) AS
    CASE WHEN w IS NULL THEN error('Window size cannot be null')
         WHEN s IS NULL THEN error('Step size cannot be null')
         WHEN o IS NULL THEN error('Origin cannot be null')
         WHEN date_part('year', w) <> 0 OR date_part('month', w) <> 0 THEN error('Window size cannot contain months')
         WHEN date_part('year', s) <> 0 OR date_part('month', s) <> 0 THEN error('Step size cannot contain months')
         WHEN bq_internal.tvf_interval_us(w) = 0 THEN error('Window size cannot be zero')
         WHEN bq_internal.tvf_interval_us(w) < 0 THEN error('Window size cannot be negative')
         WHEN bq_internal.tvf_interval_us(s) = 0 THEN error('Step size cannot be zero')
         WHEN bq_internal.tvf_interval_us(s) < 0 THEN error('Step size cannot be negative')
         WHEN bq_internal.tvf_interval_us(w) < bq_internal.tvf_interval_us(s) THEN error('Window size must be at least step size')
         WHEN main."//"(main."-"(main."+"(bq_internal.tvf_interval_us(w), bq_internal.tvf_interval_us(s)), 1), bq_internal.tvf_interval_us(s)) > 1000000 THEN error('Too many windows')
         ELSE CAST(main."//"(main."-"(main."+"(bq_internal.tvf_interval_us(w), bq_internal.tvf_interval_us(s)), 1), bq_internal.tvf_interval_us(s)) AS BIGINT) END;
CREATE OR REPLACE MACRO bq_internal.tvf_window_start(t, s, o, n) AS
    list_extract(list_transform([struct_pack(
      delta := main."-"(CAST(epoch_us(t) AS HUGEINT), CAST(epoch_us(o) AS HUGEINT)),
      origin_us := CAST(epoch_us(o) AS HUGEINT), step_us := bq_internal.tvf_interval_us(s)
    )], lambda p:
      main."-"(main."-"(main."+"(p.origin_us, p.delta), main."%"(main."+"(main."%"(p.delta, p.step_us), p.step_us), p.step_us)), main."*"(n, p.step_us))), 1);
CREATE OR REPLACE MACRO bq_internal.tvf_timestamp(us) AS
    CASE WHEN us < -62135596800000000 OR us > 253402300799999999 THEN error('Window boundary outside timestamp range')
         ELSE CAST(CAST(make_timestamp(CAST(us AS BIGINT)) AS VARCHAR) || '+00' AS TIMESTAMPTZ) END;
CREATE OR REPLACE MACRO bq_internal.tvf_indices(n) AS generate_series(0::BIGINT, main."-"(n, 1));
CREATE OR REPLACE MACRO bq_internal.tvf_require_timestamp(t) AS
    CASE WHEN typeof(t) <> 'TIMESTAMP WITH TIME ZONE' THEN error('Window column must be TIMESTAMP') ELSE true END;
CREATE OR REPLACE MACRO bq_internal.tvf_valid_boundaries(a, b) AS
    CASE WHEN a < -62135596800000000 OR b > 253402300799999999 THEN error('Window boundary outside timestamp range') ELSE true END;
CREATE OR REPLACE MACRO bq_internal.tvf_window_end(t, s, o, n, w) AS
    main."+"(bq_internal.tvf_window_start(t, s, o, n), bq_internal.tvf_interval_us(w));
CREATE OR REPLACE MACRO bq_internal.tvf_active(t, s, o, n, w) AS
    CASE WHEN t IS NULL THEN n = 0
         WHEN CAST(epoch_us(t) AS HUGEINT) < bq_internal.tvf_window_end(t, s, o, n, w)
         THEN bq_internal.tvf_valid_boundaries(bq_internal.tvf_window_start(t, s, o, n), bq_internal.tvf_window_end(t, s, o, n, w))
         ELSE false END;
CREATE OR REPLACE MACRO bq_internal.tvf_keep_column(c) AS main.lower(c) NOT IN ('window_start', 'window_end');
