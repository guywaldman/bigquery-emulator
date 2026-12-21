use bigquerysql::Type;
use bigquerysql::resolved::{
    AggregateScan, Expr, FrameUnit, GroupingSet, NullOrderMode, OrderByItem, ResolvedColumn, Scan,
    SetOperationType, Statement, Value, WindowFrameExpr,
};
use googlesql::ident;

fn col(column: &ResolvedColumn) -> String {
    format!("c{}", column.id)
}

fn columns(columns: &[ResolvedColumn]) -> String {
    if columns.is_empty() {
        "1 AS __dummy".into()
    } else {
        columns.iter().map(col).collect::<Vec<_>>().join(", ")
    }
}

fn output_type(ty: &Type) -> bool {
    if !super::expr::supported_type(ty) {
        return false;
    }
    match ty {
        Type::Bool
        | Type::Int64
        | Type::Float64
        | Type::String
        | Type::Bytes
        | Type::Numeric
        | Type::BigNumeric
        | Type::Json
        | Type::Date
        | Type::Datetime
        | Type::Time
        | Type::Timestamp => true,
        Type::Array(item) => nested_output_type(item),
        Type::Struct(fields) => fields.iter().all(|field| nested_output_type(&field.ty)),
        _ => false,
    }
}

fn nested_output_type(ty: &Type) -> bool {
    match ty {
        Type::BigNumeric | Type::Json => false,
        _ => output_type(ty),
    }
}

pub(super) fn order_item(item: &OrderByItem, widen: bool) -> Option<String> {
    if item.column_ref.is_correlated
        || item.collation.is_specified()
        || !matches!(
            item.column_ref.column.ty,
            Type::Bool
                | Type::Int64
                | Type::Float64
                | Type::String
                | Type::Numeric
                | Type::BigNumeric
                | Type::Date
                | Type::Timestamp
        )
    {
        return None;
    }
    if widen && item.column_ref.column.ty != Type::Int64 {
        return None;
    }
    let key = if widen {
        format!("CAST({} AS HUGEINT)", col(&item.column_ref.column))
    } else if matches!(item.column_ref.column.ty, Type::Float64 | Type::BigNumeric) {
        format!("bq_internal.sort_key({})", col(&item.column_ref.column))
    } else {
        col(&item.column_ref.column)
    };
    let direction = if item.is_descending { "DESC" } else { "ASC" };
    let nulls = match item.null_order {
        NullOrderMode::NullsFirst => "FIRST",
        NullOrderMode::NullsLast => "LAST",
        NullOrderMode::Unspecified if item.is_descending => "LAST",
        NullOrderMode::Unspecified => "FIRST",
    };
    Some(format!("{} {direction} NULLS {nulls}", key))
}

impl super::Lowerer<'_> {
    fn aggregate_scan(&self, scan: &AggregateScan) -> Option<String> {
        let base = &scan.base;
        let keys = base
            .group_by_list
            .iter()
            .map(|c| Some(format!("{} AS {}", self.expr(&c.expr)?, col(&c.column))))
            .collect::<Option<Vec<_>>>()?;
        let input = self.scan(&scan.input)?;
        let input = if keys.is_empty() {
            input
        } else {
            format!("SELECT *, {} FROM ({input})", keys.join(", "))
        };
        let key_ref = |expr: &Expr| {
            let Expr::ColumnRef {
                column,
                is_correlated: false,
            } = expr
            else {
                return None;
            };
            base.group_by_list
                .iter()
                .any(|c| c.column.id == column.id)
                .then(|| col(column))
        };
        let sets = base
            .grouping_set_list
            .iter()
            .map(|set| {
                Some(match set {
                    GroupingSet::Set(cols) => format!(
                        "({})",
                        cols.iter()
                            .map(key_ref)
                            .collect::<Option<Vec<_>>>()?
                            .join(", ")
                    ),
                    GroupingSet::Rollup(groups) | GroupingSet::Cube(groups) => {
                        let groups = groups
                            .iter()
                            .map(|group| {
                                Some(format!(
                                    "({})",
                                    group
                                        .column_list
                                        .iter()
                                        .map(key_ref)
                                        .collect::<Option<Vec<_>>>()?
                                        .join(", ")
                                ))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        format!(
                            "{}({})",
                            if matches!(set, GroupingSet::Rollup(_)) {
                                "ROLLUP"
                            } else {
                                "CUBE"
                            },
                            groups.join(", ")
                        )
                    }
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let output = base
            .column_list
            .iter()
            .map(|column| {
                if base.group_by_list.iter().any(|c| c.column.id == column.id) {
                    Some(col(column))
                } else if let Some(c) = base
                    .aggregate_list
                    .iter()
                    .find(|c| c.column.id == column.id)
                {
                    Some(format!("{} AS {}", self.expr(&c.expr)?, col(column)))
                } else if let Some(c) = base
                    .grouping_call_list
                    .iter()
                    .find(|c| c.output_column.id == column.id)
                {
                    if !base
                        .group_by_list
                        .iter()
                        .any(|key| key.column.id == c.group_by_column.id)
                    {
                        return None;
                    }
                    Some(format!(
                        "GROUPING({}) AS {}",
                        col(&c.group_by_column),
                        col(column)
                    ))
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()?;
        if output.is_empty() {
            return None;
        }
        let group = if sets.is_empty() {
            base.group_by_list
                .iter()
                .map(|c| col(&c.column))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            format!("GROUPING SETS ({})", sets.join(", "))
        };
        let group = if group.is_empty() {
            String::new()
        } else {
            format!(" GROUP BY {group}")
        };
        Some(format!(
            "SELECT {} FROM ({input}){group}",
            output.join(", ")
        ))
    }

    fn window_boundary(&self, boundary: &WindowFrameExpr) -> Option<String> {
        Some(match boundary {
            WindowFrameExpr::UnboundedPreceding => "UNBOUNDED PRECEDING".into(),
            WindowFrameExpr::CurrentRow => "CURRENT ROW".into(),
            WindowFrameExpr::UnboundedFollowing => "UNBOUNDED FOLLOWING".into(),
            WindowFrameExpr::OffsetPreceding(e) | WindowFrameExpr::OffsetFollowing(e) => {
                format!(
                    "bq_internal.range_frame_required({}) {}",
                    self.expr(e)?,
                    if matches!(boundary, WindowFrameExpr::OffsetPreceding(_)) {
                        "PRECEDING"
                    } else {
                        "FOLLOWING"
                    }
                )
            }
        })
    }

    pub(super) fn lower(&self, analysis: &bigquerysql::Analysis) -> Option<String> {
        let query = match analysis.statement() {
            Statement::Query(query) => query,
            Statement::Insert(insert) => return self.insert(insert),
            Statement::Update(update) => return self.update(update),
            Statement::Delete(delete) => return self.delete(delete),
            Statement::Merge(merge) => return self.merge(merge),
            Statement::Truncate(truncate) => return self.truncate(truncate),
            _ => return None,
        };
        if !query.hint_list.is_empty()
            || query
                .output_columns
                .iter()
                .any(|c| c.column.collation.is_specified() || !output_type(&c.column.ty))
        {
            return None;
        }
        if query.is_value_table {
            let [output] = query.output_columns.as_slice() else {
                return None;
            };
            if let Type::Struct(fields) = &output.column.ty {
                let source = col(&output.column);
                let fields = fields
                    .iter()
                    .enumerate()
                    .map(|(i, field)| {
                        Some(format!(
                            "struct_extract_at({source}, {}) AS {}",
                            i + 1,
                            ident(field.name.as_deref()?)
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                if fields.is_empty() {
                    return None;
                }
                return Some(format!(
                    "SELECT {} FROM ({})",
                    fields.join(", "),
                    self.scan(&query.query)?
                ));
            }
        }
        let output = query
            .output_columns
            .iter()
            .map(|c| format!("{} AS {}", col(&c.column), ident(&c.name)))
            .collect::<Vec<_>>()
            .join(", ");
        if output.is_empty() {
            return None;
        }
        Some(format!(
            "SELECT {output} FROM ({})",
            self.scan(&query.query)?
        ))
    }

    pub(super) fn scan(&self, scan: &Scan) -> Option<String> {
        if !scan.hint_list().is_empty() {
            return None;
        }
        Some(match scan {
            Scan::SingleRow => "SELECT 1 AS __dummy".into(),
            Scan::Table(t) => {
                if t.for_system_time_expr.is_some()
                    || t.column_list
                        .iter()
                        .any(|c| c.collation.is_specified() || !output_type(&c.ty))
                {
                    return None;
                }
                let cols = t
                    .column_list
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        Some(format!(
                            "{} AS {}",
                            ident(t.catalog_column(i)?.name()),
                            col(c)
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                format!(
                    "SELECT {} FROM {}",
                    if cols.is_empty() {
                        "1 AS __dummy".into()
                    } else {
                        cols.join(", ")
                    },
                    self.table(t)?
                )
            }
            Scan::Filter(f) => format!(
                "SELECT {} FROM ({}) WHERE {}",
                columns(&f.column_list),
                self.scan(&f.input)?,
                self.expr(&f.predicate)?
            ),
            Scan::Project(p) => {
                let cols = p
                    .column_list
                    .iter()
                    .map(|c| {
                        if let Some(computed) = p.exprs.iter().find(|x| x.column.id == c.id) {
                            Some(format!("{} AS {}", self.expr(&computed.expr)?, col(c)))
                        } else {
                            Some(col(c))
                        }
                    })
                    .collect::<Option<Vec<_>>>()?;
                let select = if cols.is_empty() {
                    "1 AS __dummy".into()
                } else {
                    cols.join(", ")
                };
                format!("SELECT {select} FROM ({})", self.scan(&p.input)?)
            }
            Scan::Aggregate(a) => {
                if a.base.group_by_list.iter().any(|c| {
                    c.column.collation.is_specified()
                        || !matches!(
                            c.column.ty,
                            Type::Bool
                                | Type::Int64
                                | Type::String
                                | Type::Numeric
                                | Type::Date
                                | Type::Timestamp
                        )
                }) {
                    return None;
                }
                if (!a.base.grouping_set_list.is_empty() || !a.base.grouping_call_list.is_empty())
                    && a.base.group_by_list.len() > 1
                    && a.base.group_by_list.iter().any(|c| matches!(&c.expr, Expr::ColumnRef { column, .. } if column.table_name.as_ref() == "$pre_groupby"))
                {
                    return None;
                }
                return self.aggregate_scan(a);
            }
            Scan::Join(j) => {
                let kind = j.join_type.label();
                let condition = match &j.join_expr {
                    Some(e) => self.expr(e)?,
                    None => "TRUE".into(),
                };
                format!(
                    "SELECT {} FROM ({}) {kind} JOIN ({}) ON {condition}",
                    columns(&j.column_list),
                    self.scan(&j.left)?,
                    self.scan(&j.right)?
                )
            }
            Scan::Array(a) => {
                if a.array_expr_list.len() != 1 || a.element_column_list.len() != 1 {
                    return None;
                }
                let array = self.expr(&a.array_expr_list[0])?;
                let element = col(&a.element_column_list[0]);
                let (input, array) = match &a.input {
                    Some(s) => {
                        let name = format!("__bq_array_{}", a.element_column_list[0].id);
                        (
                            format!("SELECT *, {array} AS {name} FROM ({})", self.scan(s)?),
                            name,
                        )
                    }
                    None => ("SELECT 1 AS __dummy".into(), array),
                };
                let offset = a
                    .array_offset_column
                    .as_ref()
                    .map(|c| format!(", CAST(__ordinality - 1 AS BIGINT) AS {}", col(c)))
                    .unwrap_or_default();
                let condition = match &a.join_expr {
                    Some(e) => self.expr(e)?,
                    None => "TRUE".into(),
                };
                let kind = if a.is_outer { "LEFT" } else { "INNER" };
                format!(
                    "SELECT {} FROM ({input}) {kind} JOIN LATERAL (SELECT __element AS {element}{offset} FROM UNNEST({array}) WITH ORDINALITY AS __u(__element, __ordinality)) ON {condition}",
                    columns(&a.column_list)
                )
            }
            Scan::Analytic(a) => {
                let mut computed = Vec::new();
                for group in &a.function_group_list {
                    let mut parts = Vec::new();
                    if let Some(partition) = &group.partition_by {
                        if !partition.hint_list.is_empty()
                            || partition.partition_by_list.iter().any(|c| {
                                c.is_correlated
                                    || c.column.collation.is_specified()
                                    || !matches!(
                                        c.column.ty,
                                        Type::Bool
                                            | Type::Int64
                                            | Type::String
                                            | Type::Numeric
                                            | Type::Date
                                            | Type::Timestamp
                                    )
                            })
                        {
                            return None;
                        }
                        let keys = partition
                            .partition_by_list
                            .iter()
                            .map(|c| col(&c.column))
                            .collect::<Vec<_>>();
                        if !keys.is_empty() {
                            parts.push(format!("PARTITION BY {}", keys.join(", ")));
                        }
                    }
                    for c in &group.analytic_function_list {
                        let Expr::AnalyticFunctionCall(call) = &c.expr else {
                            return None;
                        };
                        let mut window = parts.clone();
                        let widen = call.window_frame.as_ref().is_some_and(|frame| {
                            frame.unit == FrameUnit::Range
                                && (matches!(
                                    frame.start,
                                    WindowFrameExpr::OffsetPreceding(_)
                                        | WindowFrameExpr::OffsetFollowing(_)
                                ) || matches!(
                                    frame.end,
                                    WindowFrameExpr::OffsetPreceding(_)
                                        | WindowFrameExpr::OffsetFollowing(_)
                                ))
                        });
                        if let Some(order) = &group.order_by {
                            if !order.hint_list.is_empty() {
                                return None;
                            }
                            let keys = order
                                .order_by_item_list
                                .iter()
                                .map(|item| order_item(item, widen))
                                .collect::<Option<Vec<_>>>()?;
                            if !keys.is_empty() {
                                window.push(format!("ORDER BY {}", keys.join(", ")));
                            }
                        } else if widen {
                            return None;
                        }
                        if let Some(frame) = &call.window_frame {
                            window.push(format!(
                                "{} BETWEEN {} AND {}",
                                frame.unit.label(),
                                self.window_boundary(&frame.start)?,
                                self.window_boundary(&frame.end)?
                            ));
                        }
                        computed.push((c.column.id, self.analytic(call, &window.join(" "))?));
                    }
                }
                let items = a
                    .column_list
                    .iter()
                    .map(|c| {
                        if let Some((_, expr)) = computed.iter().find(|(id, _)| *id == c.id) {
                            format!("{expr} AS {}", col(c))
                        } else {
                            col(c)
                        }
                    })
                    .collect::<Vec<_>>();
                if items.is_empty() {
                    return None;
                }
                format!(
                    "SELECT {} FROM ({})",
                    items.join(", "),
                    self.scan(&a.input)?
                )
            }
            Scan::OrderBy(o) => {
                let items = o
                    .items
                    .iter()
                    .map(|item| order_item(item, false))
                    .collect::<Option<Vec<_>>>()?;
                if items.is_empty() {
                    return None;
                }
                format!(
                    "SELECT {} FROM ({}) ORDER BY {}",
                    columns(&o.column_list),
                    self.scan(&o.input)?,
                    items.join(", ")
                )
            }
            Scan::LimitOffset(l) => {
                let safe_limit =
                    |e: &Expr| matches!(e, Expr::Literal { value: Value::Int64(n), .. } if *n >= 0);
                if !safe_limit(&l.limit) || l.offset.as_ref().is_some_and(|e| !safe_limit(e)) {
                    return None;
                }
                let offset = match &l.offset {
                    Some(e) => format!(" OFFSET {}", self.expr(e)?),
                    None => String::new(),
                };
                format!(
                    "SELECT {} FROM ({}) LIMIT {}{offset}",
                    columns(&l.column_list),
                    self.scan(&l.input)?,
                    self.expr(&l.limit)?
                )
            }
            Scan::SetOperation(s) => {
                let op = match s.op_type {
                    SetOperationType::UnionAll => "UNION ALL",
                    SetOperationType::UnionDistinct => "UNION DISTINCT",
                    SetOperationType::IntersectAll => "INTERSECT ALL",
                    SetOperationType::IntersectDistinct => "INTERSECT DISTINCT",
                    SetOperationType::ExceptAll => "EXCEPT ALL",
                    SetOperationType::ExceptDistinct => "EXCEPT DISTINCT",
                };
                if s.column_list.is_empty()
                    || s.input_item_list.len() < 2
                    || (s.op_type != SetOperationType::UnionAll
                        && s.column_list.iter().any(|c| {
                            !matches!(
                                c.ty,
                                Type::Bool
                                    | Type::Int64
                                    | Type::Float64
                                    | Type::String
                                    | Type::Numeric
                                    | Type::Date
                                    | Type::Timestamp
                            )
                        }))
                {
                    return None;
                }
                let inputs =
                    s.input_item_list
                        .iter()
                        .map(|item| {
                            if item.output_column_list.len() != s.column_list.len()
                                || item.output_column_list.iter().zip(&s.column_list).any(
                                    |(a, b)| {
                                        a.ty != b.ty
                                            || a.collation.is_specified()
                                            || b.collation.is_specified()
                                    },
                                )
                            {
                                return None;
                            }
                            let cols = item
                                .output_column_list
                                .iter()
                                .zip(&s.column_list)
                                .map(|(a, b)| format!("{} AS {}", col(a), col(b)))
                                .collect::<Vec<_>>()
                                .join(", ");
                            Some(format!("(SELECT {cols} FROM ({}))", self.scan(&item.scan)?))
                        })
                        .collect::<Option<Vec<_>>>()?;
                inputs.join(&format!(" {op} "))
            }
            Scan::With(w) => {
                if w.recursive {
                    return None;
                }
                let entries = w
                    .entries
                    .iter()
                    .map(|e| {
                        let aliases = (0..e.subquery.column_list().len())
                            .map(|i| format!("__f{i}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        if aliases.is_empty() {
                            return None;
                        }
                        Some(format!(
                            "{}({aliases}) AS (SELECT {} FROM ({}))",
                            ident(&e.name),
                            columns(e.subquery.column_list()),
                            self.scan(&e.subquery)?
                        ))
                    })
                    .collect::<Option<Vec<_>>>()?;
                if entries.is_empty() {
                    return None;
                }
                format!(
                    "WITH {} SELECT {} FROM ({})",
                    entries.join(", "),
                    columns(&w.column_list),
                    self.scan(&w.query)?
                )
            }
            Scan::WithRef(w) => {
                let cols = w
                    .column_list
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("__f{i} AS {}", col(c)))
                    .collect::<Vec<_>>();
                if cols.is_empty() {
                    return None;
                }
                format!(
                    "SELECT {} FROM {}",
                    cols.join(", "),
                    ident(&w.with_query_name)
                )
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, frontend};
    use serde_json::json;

    #[test]
    fn null_window_offsets_report_validation_errors() {
        let engine = Engine::open(None).unwrap();
        let null = json!({"queryParameters":[{"name":"offset_val","parameterType":{"type":"INT64"},"parameterValue":{"value":null}}]});
        let valid = json!({"queryParameters":[{"name":"offset_val","parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
        let negative = json!({"queryParameters":[{"name":"offset_val","parameterType":{"type":"INT64"},"parameterValue":{"value":"-1"}}]});
        for frame in [
            "@offset_val PRECEDING AND CURRENT ROW",
            "2 PRECEDING AND @offset_val PRECEDING",
            "@offset_val FOLLOWING AND 2 FOLLOWING",
            "2 FOLLOWING AND @offset_val FOLLOWING",
        ] {
            let sql = format!(
                "SELECT MIN(x) OVER w AS lo, MAX(x) OVER w AS hi FROM UNNEST([1,2,3]) x WINDOW w AS (ORDER BY x RANGE BETWEEN {frame})"
            );
            assert!(
                frontend::try_prepare(&engine, "p", None, &sql, &null).is_some(),
                "{sql}"
            );
            let error = engine.query("p", &sql, &null).err().unwrap().to_string();
            assert!(
                error.contains("boundary offset value cannot be null"),
                "{sql}: {error}"
            );
            frontend::resolved_query(&engine, None, &sql, &valid);
            assert!(engine.query("p", &sql, &negative).is_err(), "{sql}");
        }
        let positional = json!({"parameterMode":"POSITIONAL","queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":null}}]});
        let sql = "SELECT MAX(x) OVER (ORDER BY x ROWS BETWEEN ? PRECEDING AND CURRENT ROW) FROM UNNEST([1,2]) x";
        assert!(frontend::try_prepare(&engine, "p", None, sql, &positional).is_some());
        assert!(engine.query("p", sql, &positional).is_err());
        for frame in [
            "CAST(NULL AS INT64) PRECEDING AND CURRENT ROW",
            "CAST(NULL AS INT64) FOLLOWING AND 2 FOLLOWING",
        ] {
            let sql = format!(
                "SELECT MIN(x) OVER (ORDER BY x ROWS BETWEEN {frame}) FROM UNNEST([1,2]) x"
            );
            assert!(engine.query("p", &sql, &json!({})).is_err(), "{sql}");
        }
    }

    #[test]
    fn resolved_window_aggregates() {
        let engine = Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "SELECT x, SUM(x) OVER w AS s, AVG(x) OVER w AS a, MIN(x) OVER w AS lo, MAX(x) OVER w AS hi, COUNTIF(x > 1) OVER w AS c FROM UNNEST([1,2,3]) x WINDOW w AS (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) ORDER BY x",
                vec![
                    json!({"x":1,"s":1,"a":1.0,"lo":1,"hi":1,"c":0}),
                    json!({"x":2,"s":3,"a":1.5,"lo":1,"hi":2,"c":1}),
                    json!({"x":3,"s":5,"a":2.5,"lo":2,"hi":3,"c":2}),
                ],
            ),
            (
                "SELECT x, MIN(x) OVER w AS lo, MAX(x) OVER w AS hi FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), 2.0]) x WINDOW w AS (ROWS BETWEEN CURRENT ROW AND CURRENT ROW) ORDER BY x",
                vec![
                    json!({"x":"NaN","lo":"NaN","hi":"NaN"}),
                    json!({"x":1.0,"lo":1.0,"hi":1.0}),
                    json!({"x":2.0,"lo":2.0,"hi":2.0}),
                ],
            ),
            (
                "SELECT AVG(x) OVER () AS a FROM UNNEST([NUMERIC '9007199254740992.000000001', NUMERIC '9007199254740992.000000003']) x LIMIT 1",
                vec![json!({"a":"9007199254740992.000000002"})],
            ),
            (
                "SELECT AVG(x) OVER () AS a, MIN(x) OVER () AS lo, MAX(x) OVER () AS hi FROM UNNEST([BIGNUMERIC '1.00000000000000000000000000000000000001', BIGNUMERIC '3.00000000000000000000000000000000000001']) x LIMIT 1",
                vec![
                    json!({"a":{"__bq_bignumeric":"2.00000000000000000000000000000000000001"},"lo":{"__bq_bignumeric":"1.00000000000000000000000000000000000001"},"hi":{"__bq_bignumeric":"3.00000000000000000000000000000000000001"}}),
                ],
            ),
        ] {
            let result = frontend::resolved_query(&engine, None, sql, &json!({}));
            assert_eq!(result.rows, expected, "{sql}");
        }
    }

    #[test]
    fn resolved_generated_arrays_are_lateral() {
        let engine = Engine::open(None).unwrap();
        let config = json!({});
        for (sql, expected) in [
            (
                "SELECT GENERATE_ARRAY(3,1,-1) AS a, GENERATE_ARRAY(1,0) AS empty, GENERATE_ARRAY(1,CAST(NULL AS INT64)) AS missing",
                vec![json!({"a":[3,2,1],"empty":[],"missing":null})],
            ),
            (
                "SELECT n,x FROM UNNEST([2,0,NULL,3]) n CROSS JOIN UNNEST(GENERATE_ARRAY(1,n)) x WHERE x>1 ORDER BY n,x",
                vec![
                    json!({"n":2,"x":2}),
                    json!({"n":3,"x":2}),
                    json!({"n":3,"x":3}),
                ],
            ),
            (
                "SELECT n,x FROM UNNEST([0,2]) n LEFT JOIN UNNEST(GENERATE_ARRAY(1,n)) x ON x>1 ORDER BY n,x",
                vec![json!({"n":0,"x":null}), json!({"n":2,"x":2})],
            ),
            (
                "SELECT x FROM UNNEST(GENERATE_ARRAY(0.5,1.5,0.5)) x ORDER BY x",
                vec![json!({"x":0.5}), json!({"x":1.0}), json!({"x":1.5})],
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, None, sql, &config).rows,
                expected,
                "{sql}"
            );
        }
        let params = json!({"parameterMode":"POSITIONAL", "queryParameters":[{"parameterType":{"type":"INT64"},"parameterValue":{"value":"3"}},{"parameterType":{"type":"INT64"},"parameterValue":{"value":"2"}}]});
        let sql = "WITH t AS (SELECT ? AS n) SELECT x,n FROM t CROSS JOIN UNNEST(GENERATE_ARRAY(?,n)) x ORDER BY x";
        assert_eq!(
            frontend::resolved_query(&engine, None, sql, &params).rows,
            vec![json!({"x":2,"n":3}), json!({"x":3,"n":3})]
        );
        assert!(
            engine
                .query("p", "SELECT GENERATE_ARRAY(1,3,0)", &config)
                .is_err()
        );
    }

    #[test]
    fn resolved_float_and_bignumeric_order() {
        let engine = Engine::open(None).unwrap();
        let config = json!({});
        for (sql, expected) in [
            (
                "SELECT x FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), -1.0, NULL]) x ORDER BY x",
                vec![
                    json!({"x":null}),
                    json!({"x":"NaN"}),
                    json!({"x":-1.0}),
                    json!({"x":1.0}),
                ],
            ),
            (
                "SELECT x FROM UNNEST([BIGNUMERIC '10', BIGNUMERIC '-2', BIGNUMERIC '2', NULL]) x ORDER BY x DESC NULLS FIRST",
                vec![
                    json!({"x":null}),
                    json!({"x":{"__bq_bignumeric":"10"}}),
                    json!({"x":{"__bq_bignumeric":"2"}}),
                    json!({"x":{"__bq_bignumeric":"-2"}}),
                ],
            ),
            (
                "SELECT x, ROW_NUMBER() OVER (ORDER BY x) AS n FROM UNNEST([1.0, CAST('NaN' AS FLOAT64), -1.0]) x ORDER BY n",
                vec![
                    json!({"x":"NaN", "n":1}),
                    json!({"x":-1.0, "n":2}),
                    json!({"x":1.0, "n":3}),
                ],
            ),
            (
                "SELECT x, ROW_NUMBER() OVER (ORDER BY x DESC) AS n FROM UNNEST([BIGNUMERIC '10', BIGNUMERIC '-2', BIGNUMERIC '2']) x ORDER BY n",
                vec![
                    json!({"x":{"__bq_bignumeric":"10"}, "n":1}),
                    json!({"x":{"__bq_bignumeric":"2"}, "n":2}),
                    json!({"x":{"__bq_bignumeric":"-2"}, "n":3}),
                ],
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, None, sql, &config).rows,
                expected,
                "{sql}"
            );
        }
    }

    #[test]
    fn resolved_scans_execute_and_unsupported_falls_back() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"x","type":"INTEGER"},{"name":"y","type":"INTEGER"}]}})).unwrap();
        engine
            .insert(
                "p",
                "d",
                "t",
                &[
                    json!({"x":1,"y":10}),
                    json!({"x":2,"y":20}),
                    json!({"x":3,"y":10}),
                ],
            )
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        for (sql, expected) in [
            (
                "SELECT x FROM t WHERE y = 10 ORDER BY x DESC LIMIT 1",
                vec![json!({"x":3})],
            ),
            (
                "SELECT a.x AS ax, b.x AS bx FROM t a JOIN t b ON a.y = b.y WHERE a.x = 1 ORDER BY b.x",
                vec![json!({"ax":1,"bx":1}), json!({"ax":1,"bx":3})],
            ),
            (
                "WITH q AS (SELECT x, y FROM t) SELECT y, COUNT(*) AS n FROM q GROUP BY y ORDER BY y",
                vec![json!({"y":10,"n":2}), json!({"y":20,"n":1})],
            ),
            (
                "SELECT x, i FROM UNNEST([10,20]) x WITH OFFSET i ORDER BY i",
                vec![json!({"x":10,"i":0}), json!({"x":20,"i":1})],
            ),
            (
                "SELECT id, element FROM (SELECT 1 id, [2,3] arr UNION ALL SELECT 2, [7]) t, t.arr element ORDER BY id, element",
                vec![
                    json!({"id":1,"element":2}),
                    json!({"id":1,"element":3}),
                    json!({"id":2,"element":7}),
                ],
            ),
            (
                "SELECT COUNT(*) AS n FROM t WHERE x = 99",
                vec![json!({"n":0})],
            ),
            (
                "WITH kv AS (SELECT 1 AS k) SELECT (SELECT k FROM kv) AS old_k |> WITH kv AS (SELECT k+1 AS k FROM kv) |> CROSS JOIN kv",
                vec![json!({"old_k":1,"k":2})],
            ),
            (
                "WITH q AS (SELECT x, y FROM t) SELECT y FROM q WHERE x = 1",
                vec![json!({"y":10})],
            ),
            (
                "SELECT x, ROW_NUMBER() OVER (ORDER BY x DESC) AS rn FROM t ORDER BY x",
                vec![
                    json!({"x":1,"rn":3}),
                    json!({"x":2,"rn":2}),
                    json!({"x":3,"rn":1}),
                ],
            ),
            (
                "SELECT x, SUM(x) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM t ORDER BY x",
                vec![
                    json!({"x":1,"s":1}),
                    json!({"x":2,"s":3}),
                    json!({"x":3,"s":5}),
                ],
            ),
            (
                "FROM (SELECT 1 AS x) |> WHERE x = 1 |> SELECT x",
                vec![json!({"x":1})],
            ),
            (
                "SELECT 2 AS x UNION ALL SELECT 1 AS x ORDER BY x",
                vec![json!({"x":1}), json!({"x":2})],
            ),
        ] {
            let result = frontend::resolved_query(&engine, Some("d"), sql, &config);
            assert_eq!(result.rows, expected, "{sql}");
            assert_eq!(result.schema["fields"][0]["type"], "INTEGER", "{sql}");
        }
        for (sql, expected_type, expected) in [
            (
                "SELECT BIGNUMERIC '2.5' AS v",
                "BIGNUMERIC",
                json!({"v":{"__bq_bignumeric":"2.5"}}),
            ),
            ("SELECT b'hi' AS v", "BYTES", json!({"v":"aGk="})),
            (
                "SELECT JSON '{\"x\":1}' AS v",
                "JSON",
                json!({"v":"{\"x\":1}"}),
            ),
            (
                "SELECT NUMERIC '2.5' AS v",
                "NUMERIC",
                json!({"v":"2.500000000"}),
            ),
            (
                "SELECT DATE '2024-02-29' AS v",
                "DATE",
                json!({"v":"2024-02-29"}),
            ),
            (
                "SELECT TIMESTAMP '2024-02-29 12:30:00+00' AS v",
                "TIMESTAMP",
                json!({"v":"1709209800.000000000"}),
            ),
        ] {
            let result = frontend::resolved_query(&engine, Some("d"), sql, &config);
            assert_eq!(result.schema["fields"][0]["type"], expected_type, "{sql}");
            assert_eq!(result.rows, vec![expected], "{sql}");
        }
        for (sql, expected) in [
            ("SELECT 1", json!({"f0_":1})),
            ("SELECT 1 AS `$foo`", json!({"$foo":1})),
            ("SELECT 1 AS x, 2 AS x", json!({"x":1,"x_1":2})),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, Some("d"), sql, &config).rows,
                vec![expected],
                "{sql}"
            );
        }
        for (sql, expected) in [
            ("SELECT [1,2] AS a", json!({"a":[1,2]})),
            ("SELECT [1,NULL] AS a", json!({"a":[1,null]})),
            ("SELECT CAST(NULL AS ARRAY<INT64>) AS a", json!({"a":null})),
            (
                "SELECT STRUCT([1,NULL] AS a) AS s",
                json!({"s":{"a":[1,null]}}),
            ),
            (
                "SELECT [STRUCT(1 AS a),STRUCT(2 AS a)] AS a",
                json!({"a":[{"a":1},{"a":2}]}),
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, Some("d"), sql, &config).rows,
                vec![expected],
                "{sql}"
            );
        }
        let sql = r#"SELECT "x'; DELETE FROM t; --" AS safe"#;
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), sql, &config).rows,
            vec![json!({"safe":"x'; DELETE FROM t; --"})]
        );
        assert_eq!(
            engine
                .query("p", "SELECT COUNT(*) AS n FROM t", &config)
                .unwrap()
                .rows,
            vec![json!({"n":3})]
        );
        for (sql, expected) in [
            ("SELECT AS STRUCT 1 AS a, 2 AS b", json!({"a":1,"b":2})),
            (
                "SELECT * FROM (SELECT AS STRUCT 1 AS a, 2 AS b)",
                json!({"a":1,"b":2}),
            ),
            (
                "SELECT (SELECT AS STRUCT 1 AS a) AS v",
                json!({"v":{"a":1}}),
            ),
        ] {
            assert_eq!(
                frontend::resolved_query(&engine, Some("d"), sql, &config).rows,
                vec![expected],
                "{sql}"
            );
        }
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"writes"},"schema":{"fields":[{"name":"x","type":"INTEGER"},{"name":"y","type":"STRING"}]}})).unwrap();
        let pipe = "SELECT NULL AS x |> WITH kv AS (SELECT x AS key,y AS value FROM t), kv2 AS (FROM kv |> SET key=key+10) |> WITH kv3 AS (FROM kv2 |> SET key=key+100) |> WITH kv AS (FROM kv3 |> SET key=key+1000) |> CROSS JOIN kv |> ORDER BY key";
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), pipe, &config).rows,
            vec![
                json!({"x":null,"key":1111,"value":10}),
                json!({"x":null,"key":1112,"value":20}),
                json!({"x":null,"key":1113,"value":10})
            ]
        );
        let sql = "INSERT INTO writes (y, x) VALUES ('first', 1), ('second', 2)";
        let result = frontend::resolved_query(&engine, Some("d"), sql, &config);
        assert_eq!(result.dml_affected_rows, Some(2));
        assert_eq!(
            engine
                .query("p", "SELECT x, y FROM writes ORDER BY x", &config)
                .unwrap()
                .rows,
            vec![json!({"x":1,"y":"first"}), json!({"x":2,"y":"second"})]
        );
        let sql = "INSERT INTO writes (x, y) SELECT x, y FROM writes WHERE x = 1";
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), sql, &config).dml_affected_rows,
            Some(1)
        );
        assert!(
            frontend::try_prepare(
                &engine,
                "p",
                Some("d"),
                "INSERT INTO writes (x) VALUES (3)",
                &config
            )
            .is_none()
        );
        let rollback = "BEGIN TRANSACTION; INSERT INTO writes (x,y) VALUES (3,'third'); ROLLBACK TRANSACTION; SELECT COUNT(*) AS n FROM writes;";
        assert_eq!(
            engine.query("p", rollback, &config).unwrap().rows,
            vec![json!({"n":3})]
        );
        let sql = "UPDATE writes SET x = x + 10 WHERE y = 'first'";
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), sql, &config).dml_affected_rows,
            Some(2)
        );
        let sql = "DELETE FROM writes WHERE x > 10";
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), sql, &config).dml_affected_rows,
            Some(2)
        );
        assert_eq!(
            engine
                .query("p", "SELECT x,y FROM writes", &config)
                .unwrap()
                .rows,
            vec![json!({"x":2,"y":"second"})]
        );
        assert!(
            frontend::try_prepare(&engine, "p", Some("d"), "SELECT AS VALUE 42", &config).is_none()
        );
        assert_eq!(
            engine
                .query("p", "SELECT AS VALUE 42", &config)
                .unwrap()
                .rows,
            vec![json!({"f0_":42})]
        );
        let sql = "SELECT APPROX_COUNT_DISTINCT(x) AS n FROM t";
        assert!(frontend::try_prepare(&engine, "p", Some("d"), sql, &config).is_none());
        assert_eq!(engine.query("p", sql, &config).unwrap().rows.len(), 1);
    }
    #[test]
    fn window_range_extreme_integer_boundaries_and_repeated_parameters() {
        let engine = Engine::open(None).unwrap();
        let config = json!({"queryParameters":[
            {"name":"max_val","parameterType":{"type":"INT64"},"parameterValue":{"value":"9223372036854775807"}},
            {"name":"min_val","parameterType":{"type":"INT64"},"parameterValue":{"value":"-9223372036854775808"}}
        ]});
        let input = "(SELECT @min_val AS x, 1 AS v UNION ALL SELECT @min_val+2, 2 UNION ALL SELECT @max_val-2, 4 UNION ALL SELECT @max_val, 8)";
        for (frame, expected) in [
            (
                "ORDER BY x RANGE BETWEEN CURRENT ROW AND 2 FOLLOWING",
                vec![3, 2, 12, 8],
            ),
            (
                "ORDER BY x DESC RANGE BETWEEN CURRENT ROW AND 2 FOLLOWING",
                vec![1, 3, 4, 12],
            ),
        ] {
            let sql = format!("SELECT x, SUM(v) OVER ({frame}) AS s FROM {input} ORDER BY x");
            let result = frontend::resolved_query(&engine, None, &sql, &config);
            assert_eq!(
                result
                    .rows
                    .iter()
                    .map(|row| row["s"].as_i64().unwrap())
                    .collect::<Vec<_>>(),
                expected,
                "{sql}"
            );
        }
        let sql = "SELECT x, SUM(v) OVER (ORDER BY x) AS s FROM (SELECT 1 AS x, 1 AS v UNION ALL SELECT 2, @max_val-2 UNION ALL SELECT 3, 1 UNION ALL SELECT 4, @min_val+2 UNION ALL SELECT 5, @min_val UNION ALL SELECT 6, @max_val) ORDER BY x";
        let rows = frontend::resolved_query(&engine, None, sql, &config).rows;
        assert_eq!(
            rows.iter()
                .map(|row| row["s"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![
                1,
                9223372036854775806,
                9223372036854775807,
                1,
                -9223372036854775807,
                0
            ]
        );
    }
    #[test]
    fn verified_nested_catalog_fields_lower() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine
            .create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":"typed"},"schema":{"fields":[
                    {"name":"n","type":"NUMERIC"}, {"name":"d","type":"DATE"},
                    {"name":"a","type":"INTEGER","mode":"REPEATED"},
                    {"name":"s","type":"RECORD","fields":[{"name":"x","type":"INTEGER"}]}
                ]}}),
            )
            .unwrap();
        engine
            .insert(
                "p",
                "d",
                "typed",
                &[json!({"n":"2.5","d":"2024-02-29","a":[1,2],"s":{"x":3}})],
            )
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        let sql = "SELECT n,d,a,s FROM typed";
        let result = frontend::resolved_query(&engine, Some("d"), sql, &config);
        assert_eq!(
            result.rows,
            vec![json!({"n":"2.500000000","d":"2024-02-29","a":[1,2],"s":{"x":3}})]
        );
        assert_eq!(result.schema["fields"][0]["type"], "NUMERIC");
        assert_eq!(result.schema["fields"][1]["type"], "DATE");
        assert_eq!(result.schema["fields"][2]["mode"], "REPEATED");
        assert_eq!(result.schema["fields"][3]["type"], "RECORD");
    }
    #[test]
    fn resolved_ctas_creates_catalog_table() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        let sql = "CREATE TABLE result AS SELECT x FROM UNNEST([1,2]) x";
        assert!(frontend::try_ctas(&engine, "p", Some("d"), sql, &config).is_some());
        engine.query("p", sql, &config).unwrap();
        let result = engine
            .query("p", "SELECT x FROM result ORDER BY x", &config)
            .unwrap();
        assert_eq!(result.rows, vec![json!({"x":1}), json!({"x":2})]);
        assert_eq!(result.schema["fields"][0]["type"], "INTEGER");
        for unsupported in [
            "CREATE TEMP TABLE t AS SELECT 1 AS x",
            "CREATE OR REPLACE TABLE result AS SELECT 1 AS x",
        ] {
            assert!(frontend::try_ctas(&engine, "p", Some("d"), unsupported, &config).is_none());
        }
    }
    #[test]
    fn grouping_sets_preserve_flags_and_aggregate_values() {
        let engine = Engine::open(None).unwrap();
        let config = json!({});
        for (sql, expected) in [
            (
                "SELECT GROUPING(a)*2+GROUPING(b) AS v FROM (SELECT 1 AS a,2 AS b) GROUP BY CUBE(a,b) ORDER BY v",
                vec![
                    json!({"v":0}),
                    json!({"v":1}),
                    json!({"v":2}),
                    json!({"v":3}),
                ],
            ),
            (
                "SELECT a,b,COUNT(*) AS n,GROUPING(a) AS ga,GROUPING(b) AS gb FROM (SELECT 1 AS a,2 AS b UNION ALL SELECT 1,3) GROUP BY ROLLUP(a,b) ORDER BY ga,gb,b",
                vec![
                    json!({"a":1,"b":2,"n":1,"ga":0,"gb":0}),
                    json!({"a":1,"b":3,"n":1,"ga":0,"gb":0}),
                    json!({"a":1,"b":null,"n":2,"ga":0,"gb":1}),
                    json!({"a":null,"b":null,"n":2,"ga":1,"gb":1}),
                ],
            ),
            (
                "WITH q AS (SELECT 1 AS a UNION ALL SELECT 1 UNION ALL SELECT 2) SELECT GROUPING(a) AS g,COUNT(DISTINCT a) AS n FROM q GROUP BY GROUPING SETS ((a),()) ORDER BY g,n",
                vec![
                    json!({"g":0,"n":1}),
                    json!({"g":0,"n":1}),
                    json!({"g":1,"n":2}),
                ],
            ),
            (
                "SELECT DISTINCT GROUPING(a) AS g FROM (SELECT 1 AS a UNION ALL SELECT 2) GROUP BY ROLLUP(a) ORDER BY g",
                vec![json!({"g":0}), json!({"g":1})],
            ),
        ] {
            let result = frontend::resolved_query(&engine, None, sql, &config);
            assert_eq!(result.rows, expected, "{sql}");
            assert_eq!(result.schema["fields"][0]["type"], "INTEGER", "{sql}");
        }
    }
    #[test]
    fn merge_single_source_and_truncate() {
        let engine = Engine::open(None).unwrap();
        engine
            .create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .unwrap();
        engine.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"id","type":"INTEGER"},{"name":"v","type":"INTEGER"}]}})).unwrap();
        engine
            .insert(
                "p",
                "d",
                "t",
                &[json!({"id":1,"v":5}), json!({"id":2,"v":null})],
            )
            .unwrap();
        let config = json!({"defaultDataset":{"datasetId":"d"}});
        let merge = |id: i64, value: &str| {
            format!(
                "MERGE t d USING (SELECT {id} AS id, {value} AS v) s ON d.id=s.id WHEN MATCHED AND d.v=5 THEN UPDATE SET v=s.v WHEN MATCHED THEN DELETE WHEN NOT MATCHED THEN INSERT (id,v) VALUES(s.id,s.v)"
            )
        };
        for (id, value) in [(1, "7"), (3, "9"), (2, "CAST(NULL AS INT64)")] {
            let sql = merge(id, value);
            assert_eq!(
                frontend::resolved_query(&engine, Some("d"), &sql, &config).dml_affected_rows,
                Some(1)
            );
        }
        assert_eq!(
            engine
                .query("p", "SELECT id,v FROM t ORDER BY id", &config)
                .unwrap()
                .rows,
            vec![json!({"id":1,"v":7}), json!({"id":3,"v":9})]
        );
        let duplicate = "MERGE t d USING (SELECT 1 AS id, 2 AS v UNION ALL SELECT 1,3) s ON d.id=s.id WHEN MATCHED THEN UPDATE SET v=s.v";
        assert!(frontend::try_prepare(&engine, "p", Some("d"), duplicate, &config).is_none());
        assert!(engine.query("p", duplicate, &config).is_err());
        assert_eq!(
            engine
                .query("p", "SELECT id,v FROM t ORDER BY id", &config)
                .unwrap()
                .rows,
            vec![json!({"id":1,"v":7}), json!({"id":3,"v":9})]
        );
        let missing_source = "MERGE t d USING (SELECT 3 AS id) s ON d.id=s.id WHEN NOT MATCHED BY SOURCE AND d.v=7 THEN DELETE";
        assert_eq!(
            frontend::resolved_query(&engine, Some("d"), missing_source, &config).dml_affected_rows,
            Some(1)
        );
        let sql = "TRUNCATE TABLE t";
        frontend::resolved_query(&engine, Some("d"), sql, &config);
        assert_eq!(
            engine
                .query("p", "SELECT COUNT(*) AS n FROM t", &config)
                .unwrap()
                .rows,
            vec![json!({"n":0})]
        );
    }
}
