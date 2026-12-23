CREATE OR REPLACE MACRO bq_internal.add_months_value(v, n) AS
    list_extract(list_transform([struct_pack(v := v, shifted := main."+"(v, to_months(CAST(n AS INTEGER))))], lambda x:
      CASE WHEN x.v IS NULL THEN NULL ELSE main."+"(x.shifted, to_days(CASE WHEN CAST(x.v AS DATE) = last_day(x.v)
        THEN main."-"(last_day(x.shifted), CAST(x.shifted AS DATE)) ELSE 0 END)) END), 1);
CREATE OR REPLACE MACRO bq_internal.add_months_date(v, n) AS
    list_extract(list_transform([struct_pack(v := v, n := n)], lambda q:
      CASE WHEN q.v IS NULL OR q.n IS NULL THEN NULL ELSE
        list_extract(list_transform([CAST(bq_internal.add_months_value(q.v, q.n) AS DATE)], lambda shifted:
          CASE WHEN shifted NOT BETWEEN DATE '0001-01-01' AND DATE '9999-12-31' THEN error('ADD_MONTHS date overflow') ELSE shifted END), 1) END), 1);
CREATE OR REPLACE MACRO bq_internal.add_months
    (v DATE, n BIGINT) AS bq_internal.add_months_date(v, n),
    (v TIMESTAMP, n BIGINT) AS
      list_extract(list_transform([struct_pack(v := v, n := n)], lambda q:
        CASE WHEN q.v IS NULL OR q.n IS NULL THEN NULL ELSE
          list_extract(list_transform([bq_internal.add_months_value(q.v, q.n)], lambda shifted:
            CASE WHEN CAST(shifted AS DATE) NOT BETWEEN DATE '0001-01-01' AND DATE '9999-12-31' THEN error('ADD_MONTHS datetime overflow') ELSE shifted END), 1) END), 1);
CREATE OR REPLACE MACRO bq_internal.next_day_number(d) AS
    CASE lower(d) WHEN 'sun' THEN 0 WHEN 'sunday' THEN 0 WHEN 'mon' THEN 1 WHEN 'monday' THEN 1
      WHEN 'tue' THEN 2 WHEN 'tuesday' THEN 2 WHEN 'wed' THEN 3 WHEN 'wednesday' THEN 3
      WHEN 'thu' THEN 4 WHEN 'thursday' THEN 4 WHEN 'fri' THEN 5 WHEN 'friday' THEN 5
      WHEN 'sat' THEN 6 WHEN 'saturday' THEN 6 ELSE error('Invalid day of week') END;
CREATE OR REPLACE MACRO bq_internal.next_day(v, d) AS
    CASE WHEN typeof(v) NOT IN ('DATE', 'TIMESTAMP', 'NULL') THEN error('NEXT_DAY requires DATE or DATETIME') ELSE
    list_extract(list_transform([struct_pack(v := CAST(v AS DATE), d := d)], lambda x:
      CASE WHEN x.v IS NULL OR x.d IS NULL THEN NULL ELSE
        list_extract(list_transform([CAST(main."+"(x.v, to_days(CAST(main."+"(main."%"(main."+"(main."-"(bq_internal.next_day_number(x.d), date_part('dow', x.v)), 6), 7), 1) AS INTEGER))) AS DATE)], lambda result:
          CASE WHEN result > DATE '9999-12-31' THEN error('NEXT_DAY date overflow') ELSE result END), 1) END), 1) END;
CREATE OR REPLACE MACRO bq_internal.months_between(a, b) AS
    CASE WHEN typeof(a) NOT IN ('DATE', 'TIMESTAMP', 'NULL') OR typeof(b) NOT IN ('DATE', 'TIMESTAMP', 'NULL') THEN error('MONTHS_BETWEEN requires DATE or DATETIME') ELSE
    list_extract(list_transform([struct_pack(a := CAST(a AS TIMESTAMP), b := CAST(b AS TIMESTAMP))], lambda x:
      CASE WHEN x.a IS NULL OR x.b IS NULL THEN NULL
        WHEN date_part('day', x.a) = date_part('day', x.b) OR
             (CAST(x.a AS DATE) = last_day(x.a) AND CAST(x.b AS DATE) = last_day(x.b))
          THEN CAST(date_diff('month', x.b, x.a) AS DOUBLE)
        ELSE main."+"(CAST(date_diff('month', x.b, x.a) AS DOUBLE),
          main."/"(main."+"(main."-"(date_part('day', x.a), date_part('day', x.b)),
            main."/"(main."-"(date_diff('microsecond', date_trunc('day', x.a), x.a), date_diff('microsecond', date_trunc('day', x.b), x.b)), 86400000000.0)), 31.0)) END), 1) END;
