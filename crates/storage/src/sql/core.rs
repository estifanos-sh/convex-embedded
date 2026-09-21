use crate::error::StorageError;
use sea_query::{
    Alias, ColumnDef as SqlColumnDef, Cond, Expr, ExprTrait, IntoCondition, Query,
    SqliteQueryBuilder, Table,
};

pub(super) const IDENTITY_KEY: &str = "identity_key";

pub(super) fn text_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("TEXT").not_null();
    col
}

pub(super) fn real_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("REAL").not_null();
    col
}

pub(super) fn blob_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("BLOB").not_null();
    col
}

pub(super) fn json_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("json").not_null();
    col
}

pub(super) fn select_where<S, E, C>(table: S, select: E, conditions: C) -> String
where
    S: AsRef<str>,
    E: IntoIterator<Item = Expr>,
    C: IntoIterator<Item = Expr>,
{
    let mut query = Query::select();
    for expr in select {
        query.expr(expr);
    }
    query
        .from(alias(table.as_ref()))
        .cond_where(all(conditions));
    query.build(SqliteQueryBuilder).0
}

pub(super) fn delete_where<S, C>(table: S, conditions: C) -> String
where
    S: AsRef<str>,
    C: IntoIterator<Item = Expr>,
{
    let mut query = Query::delete();
    query
        .from_table(alias(table.as_ref()))
        .cond_where(all(conditions));
    query.build(SqliteQueryBuilder).0
}

pub(super) fn strict(sql: &str) -> String {
    format!("{sql} STRICT")
}

pub(crate) fn drop_table(table: &str) -> String {
    Table::drop()
        .table(alias(table))
        .if_exists()
        .to_string(SqliteQueryBuilder)
}

pub(super) fn alias(name: impl AsRef<str>) -> Alias {
    Alias::new(name.as_ref())
}

pub(super) fn quote_ident(name: &str) -> String {
    debug_assert!(is_bare_ident(name) && !is_sql_keyword(name));
    format!("\"{name}\"")
}

pub(super) fn placeholder() -> Expr {
    Expr::val(0)
}

pub(super) fn placeholder_limit_sql(sql: &str) -> String {
    sql.strip_suffix(" LIMIT 0")
        .map_or_else(|| sql.to_owned(), |prefix| format!("{prefix} LIMIT ?"))
}

pub(super) fn pin_index(sql: &str, from_table: &str, index: &str) -> String {
    sql.replacen(
        &format!("FROM \"{from_table}\""),
        &format!("FROM \"{from_table}\" INDEXED BY {index}"),
        1,
    )
}

pub(super) fn validate_bare_ident(name: &str) -> Result<(), StorageError> {
    if is_bare_ident(name) && !is_sql_keyword(name) {
        Ok(())
    } else {
        Err(StorageError::InvalidIdent(name.to_owned()))
    }
}

pub(super) fn is_bare_ident(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn is_sql_keyword(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "all"
            | "and"
            | "as"
            | "by"
            | "create"
            | "delete"
            | "drop"
            | "exists"
            | "from"
            | "group"
            | "if"
            | "in"
            | "index"
            | "insert"
            | "into"
            | "is"
            | "key"
            | "limit"
            | "not"
            | "null"
            | "on"
            | "or"
            | "order"
            | "primary"
            | "select"
            | "table"
            | "unique"
            | "update"
            | "values"
            | "where"
    )
}

pub(super) fn eq(column: &str) -> Expr {
    Expr::col(alias(column)).eq(placeholder())
}

pub(super) fn gt(column: &str) -> Expr {
    Expr::col(alias(column)).gt(placeholder())
}

pub(super) fn gte(column: &str) -> Expr {
    Expr::col(alias(column)).gte(placeholder())
}

pub(super) fn lt(column: &str) -> Expr {
    Expr::col(alias(column)).lt(placeholder())
}

pub(super) fn lte(column: &str) -> Expr {
    Expr::col(alias(column)).lte(placeholder())
}

pub(super) fn expr(expression: Expr) -> Cond {
    expression.into_condition()
}

pub(super) fn all<I>(conditions: I) -> Cond
where
    I: IntoIterator,
    I::Item: IntoCondition,
{
    conditions
        .into_iter()
        .fold(Cond::all(), sea_query::Condition::add)
}

pub(super) fn any<I>(conditions: I) -> Cond
where
    I: IntoIterator,
    I::Item: IntoCondition,
{
    conditions
        .into_iter()
        .fold(Cond::any(), sea_query::Condition::add)
}

pub(super) fn merge(left: Cond, right: Cond) -> Cond {
    all([left, right])
}
