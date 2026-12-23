use bigquerysql::Type;
use bigquerysql::resolved::{
    DeleteStmt, DmlValue, Expr, InsertMode, InsertSource, InsertStmt, MergeActionType,
    MergeMatchType, MergeStmt, Scan, TableScan, TruncateStmt, UpdateStmt, Value,
};

fn at_most_one(scan: &Scan) -> bool {
    match scan {
        Scan::SingleRow => true,
        Scan::Project(p) => at_most_one(&p.input),
        Scan::Filter(f) => at_most_one(&f.input),
        Scan::OrderBy(o) => at_most_one(&o.input),
        Scan::LimitOffset(l) => {
            matches!(
                &l.limit,
                Expr::Literal {
                    value: Value::Int64(0 | 1),
                    ..
                }
            ) || at_most_one(&l.input)
        }
        _ => false,
    }
}

impl super::Lowerer<'_> {
    pub(super) fn target_columns(
        table: &TableScan,
    ) -> Option<std::collections::HashMap<usize, String>> {
        if !table.hint_list.is_empty() || table.for_system_time_expr.is_some() {
            return None;
        }
        table
            .column_list
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if !matches!(
                    c.ty,
                    Type::Bool | Type::Int64 | Type::Float64 | Type::String
                ) || c.collation.is_specified()
                {
                    return None;
                }
                Some((c.id, googlesql::ident(table.catalog_column(i)?.name())))
            })
            .collect()
    }

    pub(super) fn delete(&self, statement: &DeleteStmt) -> Option<String> {
        if !statement.hint_list.is_empty() || statement.assert_rows_modified.is_some() {
            return None;
        }
        Some(format!(
            "DELETE FROM {} WHERE {}",
            self.table(&statement.table_scan)?,
            self.expr(&statement.where_expr)?
        ))
    }

    pub(super) fn update(&self, statement: &UpdateStmt) -> Option<String> {
        if !statement.hint_list.is_empty()
            || statement.assert_rows_modified.is_some()
            || statement.from_scan.is_some()
            || statement.update_item_list.is_empty()
        {
            return None;
        }
        let items = statement
            .update_item_list
            .iter()
            .map(|item| {
                let Expr::ColumnRef {
                    column,
                    is_correlated: false,
                } = &item.target
                else {
                    return None;
                };
                let DmlValue::Value(value) = &item.set_value else {
                    return None;
                };
                let target = self.column_overrides.get(&column.id)?;
                Some(format!("{target} = {}", self.expr(value)?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(format!(
            "UPDATE {} SET {} WHERE {}",
            self.table(&statement.table_scan)?,
            items.join(", "),
            self.expr(&statement.where_expr)?
        ))
    }

    pub(super) fn truncate(&self, statement: &TruncateStmt) -> Option<String> {
        if !statement.hint_list.is_empty()
            || !statement.table_scan.hint_list.is_empty()
            || statement.table_scan.for_system_time_expr.is_some()
        {
            return None;
        }
        Some(format!(
            "TRUNCATE TABLE {}",
            self.table(&statement.table_scan)?
        ))
    }

    pub(super) fn merge(&self, statement: &MergeStmt) -> Option<String> {
        if !statement.hint_list.is_empty()
            || !at_most_one(&statement.from_scan)
            || statement.when_clause_list.is_empty()
        {
            return None;
        }
        let source = self.scan(&statement.from_scan)?;
        let condition = self.expr(&statement.merge_expr)?;
        let clauses = statement
            .when_clause_list
            .iter()
            .map(|clause| {
                let kind = match clause.match_type {
                    MergeMatchType::Matched => "MATCHED",
                    MergeMatchType::NotMatchedByTarget => "NOT MATCHED",
                    MergeMatchType::NotMatchedBySource => "NOT MATCHED BY SOURCE",
                };
                let condition = match &clause.match_expr {
                    Some(expr) => format!(" AND {}", self.expr(expr)?),
                    None => String::new(),
                };
                let action = match clause.action_type {
                    MergeActionType::Delete
                        if clause.insert_row.is_none() && clause.update_item_list.is_empty() =>
                    {
                        "DELETE".to_string()
                    }
                    MergeActionType::Update
                        if clause.insert_row.is_none() && !clause.update_item_list.is_empty() =>
                    {
                        let items = clause
                            .update_item_list
                            .iter()
                            .map(|item| {
                                let Expr::ColumnRef {
                                    column,
                                    is_correlated: false,
                                } = &item.target
                                else {
                                    return None;
                                };
                                let DmlValue::Value(value) = &item.set_value else {
                                    return None;
                                };
                                Some(format!(
                                    "{} = {}",
                                    self.column_overrides.get(&column.id)?,
                                    self.expr(value)?
                                ))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        format!("UPDATE SET {}", items.join(", "))
                    }
                    MergeActionType::Insert if clause.update_item_list.is_empty() => {
                        let row = clause.insert_row.as_ref()?;
                        if clause.insert_column_list.len()
                            != statement.table_scan.table.columns().len()
                            || row.value_list.len() != clause.insert_column_list.len()
                        {
                            return None;
                        }
                        let cols = clause
                            .insert_column_list
                            .iter()
                            .map(|c| self.column_overrides.get(&c.id).cloned())
                            .collect::<Option<Vec<_>>>()?;
                        let values = row
                            .value_list
                            .iter()
                            .map(|value| match value {
                                DmlValue::Value(expr) => self.expr(expr),
                                _ => None,
                            })
                            .collect::<Option<Vec<_>>>()?;
                        format!(
                            "INSERT ({}) VALUES ({})",
                            cols.join(", "),
                            values.join(", ")
                        )
                    }
                    _ => return None,
                };
                Some(format!("WHEN {kind}{condition} THEN {action}"))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(format!(
            "MERGE INTO {} USING ({source}) AS __source ON {condition} {}",
            self.table(&statement.table_scan)?,
            clauses.join(" ")
        ))
    }

    pub(super) fn insert(&self, insert: &InsertStmt) -> Option<String> {
        let table = &insert.table_scan;
        if !insert.hint_list.is_empty()
            || !table.hint_list.is_empty()
            || table.for_system_time_expr.is_some()
            || insert.insert_mode != InsertMode::OrError
            || insert.assert_rows_modified.is_some()
            || insert.insert_column_list.len() != table.table.columns().len()
            || insert.insert_column_list.iter().any(|c| {
                !matches!(
                    c.ty,
                    Type::Bool | Type::Int64 | Type::Float64 | Type::String
                )
            })
        {
            return None;
        }
        let columns = insert
            .insert_column_list
            .iter()
            .map(|column| {
                let index = table.column_list.iter().position(|c| c.id == column.id)?;
                Some(googlesql::ident(table.catalog_column(index)?.name()))
            })
            .collect::<Option<Vec<_>>>()?;
        let source = match &insert.source {
            InsertSource::Rows(rows) => {
                if rows.is_empty() {
                    return None;
                }
                let rows = rows
                    .iter()
                    .map(|row| {
                        if row.value_list.len() != columns.len() {
                            return None;
                        }
                        let values = row
                            .value_list
                            .iter()
                            .map(|value| match value {
                                DmlValue::Value(
                                    expr @ (Expr::Literal { .. } | Expr::Parameter { .. }),
                                ) => self.expr(expr),
                                _ => None,
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Some(format!("({})", values.join(", ")))
                    })
                    .collect::<Option<Vec<_>>>()?;
                format!("VALUES {}", rows.join(", "))
            }
            InsertSource::Query {
                query,
                output_column_list,
            } => {
                if output_column_list.len() != columns.len()
                    || output_column_list
                        .iter()
                        .zip(&insert.insert_column_list)
                        .any(|(a, b)| a.ty != b.ty)
                {
                    return None;
                }
                let projection = output_column_list
                    .iter()
                    .map(|c| format!("c{}", c.id))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("SELECT {projection} FROM ({})", self.scan(query)?)
            }
        };
        Some(format!(
            "INSERT INTO {} ({}) {source}",
            self.table(table)?,
            columns.join(", ")
        ))
    }
}
