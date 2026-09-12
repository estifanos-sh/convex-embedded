use crate::error::StorageError;
use sea_query::{
    Alias, ColumnDef as SqlColumnDef, Cond, Expr, ExprTrait, IntoCondition, Query,
    SqliteQueryBuilder, Table,
};

pub(super) const IDENTITY_KEY: &str = "identity_key";
pub(super) const TABLE_NAME: &str = "table_name";
pub(super) const CREATED_TIME: &str = "created_time_ms";
pub(super) const UPDATED_TIME: &str = "updated_time_ms";
pub(super) const COMMIT_SEQ: &str = "commit_seq";
pub(super) const SOURCE: &str = "source";
pub(super) const NAME: &str = "name";
pub(super) const ARGS: &str = "args";
pub(super) const STATUS: &str = "status";
pub(super) const KEY: &str = "key";
pub(super) const BYTES: &str = "bytes";
pub(super) const FRONTIER: &str = "frontier";
pub(super) const DOCUMENT_ID: &str = "document_id";
pub(super) const STATE: &str = "state";
pub(super) const SHA256: &str = "sha256";
pub(super) const LEASE_UNTIL: &str = "lease_until_ms";
pub(super) const KIND: &str = "kind";
pub(super) const WATERMARK: &str = "watermark";
pub(super) const SERVER_DOCUMENT_ID: &str = "server_document_id";
pub(super) const REV_ROOT_ID: &str = "rev_root_id";
pub(super) const REV_NODE_ID: &str = "rev_node_id";
pub(super) const SERVER_BASE: &str = "server_base";
pub(super) const LOGICAL_CLOCK: &str = "logical_clock";
pub(super) const UPDATED_COMMIT_SEQ: &str = "updated_commit_seq";

pub(super) fn text_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("TEXT").not_null();
    col
}

pub(super) fn nullable_text_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("TEXT");
    col
}

pub(super) fn integer_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("INTEGER").not_null();
    col
}

pub(super) fn nullable_integer_col(name: &str) -> SqlColumnDef {
    let mut col = SqlColumnDef::new(alias(name));
    col.custom("INTEGER");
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

pub(super) fn write<I, S>(table: S, columns: I, value_count: usize, replace: bool) -> String
where
    I: IntoIterator,
    I::Item: AsRef<str>,
    S: AsRef<str>,
{
    let mut query = Query::insert();
    if replace {
        query.replace();
    }
    query
        .into_table(alias(table.as_ref()))
        .columns(columns.into_iter().map(|c| alias(c.as_ref())))
        .values_panic(std::iter::repeat_with(placeholder).take(value_count));
    query.build(SqliteQueryBuilder).0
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

/// `SeaQuery` 1.0 only exposes literal SELECT limits; scans keep page size as a Turso bind value so
/// the same statement cache entry works across page sizes.
pub(super) fn placeholder_limit_sql(sql: &str) -> String {
    sql.strip_suffix(" LIMIT 0")
        .map_or_else(|| sql.to_owned(), |prefix| format!("{prefix} LIMIT ?"))
}

/// Splice `INDEXED BY <index>` after a single-table `FROM "<from_table>"` clause (SELECT or DELETE).
/// `from_table` is the unaliased table name `SeaQuery` emits double-quoted; `index` is a bare,
/// already-validated identifier matching turso's unquoted `INDEXED BY` grammar.
pub(super) fn pin_index(sql: &str, from_table: &str, index: &str) -> String {
    sql.replacen(
        &format!("FROM \"{from_table}\""),
        &format!("FROM \"{from_table}\" INDEXED BY {index}"),
        1,
    )
}

/// Pin the composite-PK auto-index for a point read/delete keyed on a PK prefix of `table`.
///
/// turso 0.7 otherwise mis-costs that auto-index against a FULL (non-partial) secondary index that
/// shares the PK's leading columns and seeks only the shared prefix, residual-filtering the remaining
/// PK columns across the whole `identity_key` partition.
///
/// `sqlite_autoindex_<table>_1` is `SQLite`'s stable name for the implicit index backing a composite
/// `PRIMARY KEY` (these tables carry rowids, so the PK is a separate unique index, not the rowid).
/// Pinning it adds no storage and needs no schema change, so the physical layout is untouched —
/// every database that ever created these tables already carries the auto-index. This differs from
/// the doc-table `by_id` fix, which builds an *explicit* index: that one is also reused by
/// `withIndex("by_id")` and its PK is only two columns, so duplication is cheap and earns its keep;
/// here an explicit index would duplicate the entire (often 5-column) PK for no extra reach.
///
/// The cost is coupling to the auto-index name. A future turso rename would fail `prepare` loudly
/// rather than silently regressing the plan, and `tests/explain.rs` pins the plan so the rename
/// surfaces at CI. `read_doc` keeps its own explicit-index pin (different index, different rationale).
pub(super) fn pin_pk_autoindex(sql: &str, table: &str) -> String {
    pin_index(sql, table, &format!("sqlite_autoindex_{table}_1"))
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

pub(super) fn ne(column: &str) -> Expr {
    Expr::col(alias(column)).ne(placeholder())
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
