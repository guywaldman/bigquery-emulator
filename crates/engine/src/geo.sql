CREATE OR REPLACE MACRO bq_geo.ST_ASTEXT(value) AS regexp_replace(main.ST_AsText(value::GEOMETRY), '([A-Z]+) \(', '\1(', 'g');
CREATE OR REPLACE MACRO bq_geo.ST_ASGEOJSON(value) AS main.ST_AsGeoJSON(value::GEOMETRY)::VARCHAR;
CREATE OR REPLACE MACRO bq_geo.ST_GEOGPOINT(lon, lat) AS (
 CASE WHEN lon IS NULL OR lat IS NULL THEN NULL
      WHEN NOT isfinite(lon::DOUBLE) OR NOT isfinite(lat::DOUBLE) OR lat::DOUBLE < -90 OR lat::DOUBLE > 90 THEN error('invalid longitude or latitude')
      ELSE printf('POINT (%s %s)', (CASE WHEN lon::DOUBLE BETWEEN -180 AND 180 THEN lon::DOUBLE ELSE main."-"(main."%"(main."+"(main."%"(main."+"(lon::DOUBLE, 180.0), 360.0), 360.0), 360.0), 180.0) END)::VARCHAR, lat::VARCHAR)::GEOMETRY END
);
CREATE OR REPLACE MACRO bq_geo.ST_GEOGFROMTEXT(wkt) AS (
 CASE WHEN wkt IS NULL THEN NULL
 WHEN ends_with(upper(trim(main.ST_AsText(wkt::GEOMETRY))), ' EMPTY') THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY
 WHEN json_extract_string(ST_AsGeoJSON(wkt::GEOMETRY), '$.type') = 'Point'
 THEN ST_GEOGPOINT((try_cast(json_extract(ST_AsGeoJSON(wkt::GEOMETRY), '$.coordinates') AS DOUBLE[]))[1], (try_cast(json_extract(ST_AsGeoJSON(wkt::GEOMETRY), '$.coordinates') AS DOUBLE[]))[2])
 ELSE wkt::GEOMETRY END
);
CREATE OR REPLACE MACRO bq_geo.ST_GEOGFROMGEOJSON(value) AS (ST_GEOGFROMTEXT(ST_AsText(ST_GeomFromGeoJSON(value::VARCHAR))));
CREATE OR REPLACE MACRO bq_geo.ST_X(g) AS (CASE WHEN g IS NULL THEN NULL WHEN json_extract_string(ST_AsGeoJSON(g::GEOMETRY), '$.type') <> 'Point' THEN error('ST_X requires a point') ELSE (json_extract(ST_AsGeoJSON(g::GEOMETRY), '$.coordinates')::DOUBLE[])[1] END);
CREATE OR REPLACE MACRO bq_geo.ST_Y(g) AS (CASE WHEN g IS NULL THEN NULL WHEN json_extract_string(ST_AsGeoJSON(g::GEOMETRY), '$.type') <> 'Point' THEN error('ST_Y requires a point') ELSE (json_extract(ST_AsGeoJSON(g::GEOMETRY), '$.coordinates')::DOUBLE[])[2] END);
CREATE OR REPLACE MACRO bq_geo.ST_DISTANCE(a,b) AS list_extract(list_transform([struct_pack(a := a, b := b)], lambda v:
 CASE WHEN v.a IS NULL OR v.b IS NULL THEN NULL ELSE 12742017.6 * asin(sqrt(least(1.0, pow(sin(radians(ST_Y(v.b)-ST_Y(v.a))/2),2) + cos(radians(ST_Y(v.a))) * cos(radians(ST_Y(v.b))) * pow(sin(radians(ST_X(v.b)-ST_X(v.a))/2),2)))) END), 1);
CREATE OR REPLACE MACRO bq_geo.ST_DWITHIN(a,b,meters) AS list_extract(list_transform([struct_pack(a := a, b := b, meters := meters)], lambda v:
 CASE WHEN v.a IS NULL OR v.b IS NULL OR v.meters IS NULL THEN NULL WHEN v.meters < 0 THEN error('distance must be nonnegative') ELSE ST_DISTANCE(v.a,v.b) <= v.meters END), 1);
CREATE OR REPLACE MACRO bq_geo.bq_polygon_point(poly, point, include_boundary) AS (
 WITH points AS (
  SELECT (try_cast(json_extract(ST_AsGeoJSON(point::GEOMETRY), '$.coordinates') AS DOUBLE[]))[1] AS x, (try_cast(json_extract(ST_AsGeoJSON(point::GEOMETRY), '$.coordinates') AS DOUBLE[]))[2] AS y, try_cast(json_extract(ST_AsGeoJSON(poly::GEOMETRY), '$.coordinates') AS DOUBLE[][][]) AS rings
 ), edges AS (
  SELECT x, y, ring[i][1] AS x1, ring[i][2] AS y1, ring[i+1][1] AS x2, ring[i+1][2] AS y2
  FROM points, UNNEST(rings) AS r(ring), UNNEST(range(1, len(ring))) AS edge(i)
 ), tests AS (
  SELECT *, abs((x-x1)*(y2-y1)-(y-y1)*(x2-x1)) < 1e-12 AND x BETWEEN least(x1,x2) AND greatest(x1,x2) AND y BETWEEN least(y1,y2) AND greatest(y1,y2) AS boundary,
   ((y1 > y) <> (y2 > y)) AND x < (x2-x1)*(y-y1)/nullif(y2-y1,0)+x1 AS crossing
  FROM edges
 ) SELECT CASE WHEN coalesce(bool_or(abs(x2-x1) > 180),false) THEN error('antimeridian-crossing polygons are unsupported') WHEN coalesce(bool_or(boundary),false) THEN any_value(include_boundary) ELSE count(*) FILTER (WHERE crossing) % 2 = 1 END FROM tests
);
CREATE OR REPLACE MACRO bq_geo.bq_line_point(line, point, include_boundary) AS bq_geo_line_predicate(ST_ASGEOJSON(line), ST_ASGEOJSON(point), CASE WHEN include_boundary THEN 0 ELSE 1 END);
CREATE OR REPLACE MACRO bq_geo.bq_line_equals(a, b) AS bq_geo_line_predicate(ST_ASGEOJSON(a), ST_ASGEOJSON(b), 2);
CREATE OR REPLACE MACRO bq_geo.ST_CONTAINS(a,b) AS (CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'Polygon' AND json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Point' THEN bq_polygon_point(a,b,false) WHEN json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'LineString' AND json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Point' THEN bq_line_point(a,b,false) ELSE error('ST_CONTAINS supports polygon-point and line-point only') END);
CREATE OR REPLACE MACRO bq_geo.ST_INTERSECTS(a,b) AS (CASE WHEN a IS NULL OR b IS NULL THEN NULL WHEN json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'Polygon' AND json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Point' THEN bq_polygon_point(a,b,true) WHEN json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Polygon' AND json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'Point' THEN bq_polygon_point(b,a,true) WHEN json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'LineString' AND json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Point' THEN bq_line_point(a,b,true) WHEN json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'LineString' AND json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'Point' THEN bq_line_point(b,a,true) WHEN json_extract_string(ST_AsGeoJSON(a::GEOMETRY),'$.type') = 'Point' AND json_extract_string(ST_AsGeoJSON(b::GEOMETRY),'$.type') = 'Point' THEN (try_cast(json_extract(ST_AsGeoJSON(a::GEOMETRY), '$.coordinates') AS DOUBLE[])) = (try_cast(json_extract(ST_AsGeoJSON(b::GEOMETRY), '$.coordinates') AS DOUBLE[])) ELSE error('ST_INTERSECTS supports polygon-point and point-point only') END);

CREATE OR REPLACE MACRO bq_geo.ST_ASWKB(value) AS main.ST_AsWKB(value::GEOMETRY);
CREATE OR REPLACE MACRO bq_geo.ST_GEOGFROMWKB(value) AS ST_GEOGFROMTEXT(main.ST_AsText(main.ST_GeomFromWKB(value)));
CREATE OR REPLACE MACRO bq_geo.ST_DIMENSION(value) AS bq_geo_info(ST_ASGEOJSON(value), 0);
CREATE OR REPLACE MACRO bq_geo.ST_NUMPOINTS(value) AS bq_geo_info(ST_ASGEOJSON(value), 1);
CREATE OR REPLACE MACRO bq_geo.ST_NPOINTS(value) AS ST_NUMPOINTS(value);
CREATE OR REPLACE MACRO bq_geo.ST_NUMGEOMETRIES(value) AS bq_geo_info(ST_ASGEOJSON(value), 2);
CREATE OR REPLACE MACRO bq_geo.ST_ISEMPTY(value) AS (CASE WHEN value IS NULL THEN NULL ELSE ST_NUMPOINTS(value) = 0 END);

CREATE OR REPLACE MACRO bq_geo.ST_LENGTH(value, use_spheroid := false) AS
    CASE WHEN value IS NULL OR use_spheroid IS NULL THEN NULL
         WHEN use_spheroid THEN error('spheroid length unsupported')
         ELSE bq_geo_measure(ST_ASGEOJSON(value), false) END;
CREATE OR REPLACE MACRO bq_geo.ST_AREA(value, use_spheroid := false) AS
    CASE WHEN value IS NULL OR use_spheroid IS NULL THEN NULL
         WHEN use_spheroid THEN error('spheroid area unsupported')
         ELSE bq_geo_measure(ST_ASGEOJSON(value), true) END;

CREATE OR REPLACE MACRO bq_geo.ST_COVERS(a, b) AS (
 CASE WHEN a IS NULL OR b IS NULL THEN NULL
      WHEN ST_ISEMPTY(a) OR ST_ISEMPTY(b) THEN false
      WHEN json_extract_string(main.ST_AsGeoJSON(a::GEOMETRY), '$.type') = 'Polygon'
       AND json_extract_string(main.ST_AsGeoJSON(b::GEOMETRY), '$.type') = 'Point'
       THEN bq_polygon_point(a, b, true)
      WHEN json_extract_string(main.ST_AsGeoJSON(a::GEOMETRY), '$.type') = 'LineString'
       AND json_extract_string(main.ST_AsGeoJSON(b::GEOMETRY), '$.type') = 'Point'
       THEN bq_line_point(a, b, true)
      WHEN json_extract_string(main.ST_AsGeoJSON(a::GEOMETRY), '$.type') = 'Point'
       AND json_extract_string(main.ST_AsGeoJSON(b::GEOMETRY), '$.type') = 'Point'
       THEN ST_X(a) = ST_X(b) AND ST_Y(a) = ST_Y(b)
      ELSE error('ST_COVERS supports polygon-point, line-point and point-point only') END
);
CREATE OR REPLACE MACRO bq_geo.ST_WITHIN(a, b) AS ST_CONTAINS(b, a);
CREATE OR REPLACE MACRO bq_geo.ST_DISJOINT(a, b) AS (NOT ST_INTERSECTS(a, b));
CREATE OR REPLACE MACRO bq_geo.ST_EQUALS(a, b) AS (
 CASE WHEN a IS NULL OR b IS NULL THEN NULL
      WHEN ST_ISEMPTY(a) OR ST_ISEMPTY(b) THEN ST_ISEMPTY(a) AND ST_ISEMPTY(b)
      WHEN json_extract_string(main.ST_AsGeoJSON(a::GEOMETRY), '$.type') = 'Point'
       AND json_extract_string(main.ST_AsGeoJSON(b::GEOMETRY), '$.type') = 'Point'
       THEN ST_X(a) = ST_X(b) AND ST_Y(a) = ST_Y(b)
      WHEN json_extract_string(main.ST_AsGeoJSON(a::GEOMETRY), '$.type') = 'LineString'
       AND json_extract_string(main.ST_AsGeoJSON(b::GEOMETRY), '$.type') = 'LineString'
       THEN bq_line_equals(a, b)
      ELSE error('ST_EQUALS supports point-point and simple line-line only') END
);
CREATE OR REPLACE MACRO bq_geo.ST_UNION(a, b) AS (SELECT CASE WHEN v.a IS NULL OR v.b IS NULL THEN NULL
      WHEN ST_ISEMPTY(v.a) THEN v.b::GEOMETRY WHEN ST_ISEMPTY(v.b) THEN v.a::GEOMETRY
      WHEN json_extract_string(main.ST_AsGeoJSON(v.a::GEOMETRY), '$.type') = 'Point'
       AND json_extract_string(main.ST_AsGeoJSON(v.b::GEOMETRY), '$.type') = 'Point'
       THEN CASE WHEN ST_EQUALS(v.a, v.b) THEN v.a::GEOMETRY
                 ELSE ST_GEOGFROMTEXT(printf('MULTIPOINT(%s %s,%s %s)', CAST(ST_X(v.a) AS VARCHAR), CAST(ST_Y(v.a) AS VARCHAR), CAST(ST_X(v.b) AS VARCHAR), CAST(ST_Y(v.b) AS VARCHAR))) END
      ELSE error('ST_UNION supports point-point only') END FROM (SELECT struct_pack(a := a, b := b) AS v));
CREATE OR REPLACE MACRO bq_geo.ST_INTERSECTION(a, b) AS (SELECT CASE WHEN v.a IS NULL OR v.b IS NULL THEN NULL
      WHEN ST_ISEMPTY(v.a) OR ST_ISEMPTY(v.b) THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY
      WHEN NOT ST_INTERSECTS(v.a, v.b) THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY
      WHEN json_extract_string(main.ST_AsGeoJSON(v.a::GEOMETRY), '$.type') = 'Point' THEN v.a::GEOMETRY
      WHEN json_extract_string(main.ST_AsGeoJSON(v.b::GEOMETRY), '$.type') = 'Point' THEN v.b::GEOMETRY
      ELSE error('ST_INTERSECTION supports point-point and polygon-point only') END FROM (SELECT struct_pack(a := a, b := b) AS v));
CREATE OR REPLACE MACRO bq_geo.ST_DIFFERENCE(a, b) AS (SELECT CASE WHEN v.a IS NULL OR v.b IS NULL THEN NULL
      WHEN ST_ISEMPTY(v.a) THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY WHEN ST_ISEMPTY(v.b) THEN v.a::GEOMETRY
      WHEN json_extract_string(main.ST_AsGeoJSON(v.a::GEOMETRY), '$.type') = 'Point'
       AND json_extract_string(main.ST_AsGeoJSON(v.b::GEOMETRY), '$.type') = 'Point'
       THEN CASE WHEN ST_EQUALS(v.a, v.b) THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY ELSE v.a::GEOMETRY END
      ELSE error('ST_DIFFERENCE supports point-point only') END FROM (SELECT struct_pack(a := a, b := b) AS v));
CREATE OR REPLACE MACRO bq_geo.ST_CENTROID(value) AS (SELECT CASE WHEN v IS NULL THEN NULL WHEN ST_ISEMPTY(v) THEN 'GEOMETRYCOLLECTION EMPTY'::GEOMETRY
      WHEN json_extract_string(main.ST_AsGeoJSON(v::GEOMETRY), '$.type') = 'Point' THEN v::GEOMETRY
      ELSE error('ST_CENTROID supports points only') END FROM (SELECT value AS v));

CREATE OR REPLACE MACRO bq_geo.ST_UNION_AGG(value) AS
    CAST(bq_geo_point_aggregate(list(ST_ASGEOJSON(value)), false) AS GEOMETRY);
CREATE OR REPLACE MACRO bq_geo.ST_CENTROID_AGG(value) AS
    CAST(bq_geo_point_aggregate(list(ST_ASGEOJSON(value)), true) AS GEOMETRY);
