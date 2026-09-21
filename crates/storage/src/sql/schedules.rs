use super::core::{
    alias, all, any, delete_where, eq, expr, integer_col, lt, lte, merge, nullable_integer_col,
    pin_pk_autoindex, placeholder, strict, text_col, write, ARGS, CREATED_TIME, IDENTITY_KEY, KIND,
    LEASE_UNTIL, NAME, STATE, UPDATED_TIME,
};
use sea_query::{Expr, Index, Order as SqlOrder, Query, SqliteQueryBuilder, Table};
use std::sync::LazyLock;

const SCHEDULES: &str = "__embedded_schedules";
const JOB_ID: &str = "job_id";
const DUE_TIME: &str = "due_time_ms";

fn schedule_select(query: &mut sea_query::SelectStatement) {
    query
        .expr(Expr::col(alias(JOB_ID)))
        .expr(Expr::col(alias(KIND)))
        .expr(Expr::col(alias(NAME)))
        .expr(Expr::col(alias(ARGS)))
        .expr(Expr::col(alias(DUE_TIME)))
        .expr(Expr::col(alias(STATE)))
        .expr(Expr::col(alias(LEASE_UNTIL)))
        .expr(Expr::col(alias(CREATED_TIME)))
        .expr(Expr::col(alias(UPDATED_TIME)));
}

/// The statements over the schedules tables.
#[derive(Clone, Copy)]
pub(crate) struct Schedules;

impl Schedules {
    pub(crate) fn create_schedules(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            strict(
                &Table::create()
                    .table(alias(SCHEDULES))
                    .if_not_exists()
                    .col(text_col(IDENTITY_KEY))
                    .col(text_col(JOB_ID))
                    .col(text_col(KIND))
                    .col(text_col(NAME))
                    .col(text_col(ARGS))
                    .col(integer_col(DUE_TIME))
                    .col(text_col(STATE))
                    .col(nullable_integer_col(LEASE_UNTIL))
                    .col(integer_col(CREATED_TIME))
                    .col(integer_col(UPDATED_TIME))
                    .primary_key(Index::create().col(alias(IDENTITY_KEY)).col(alias(JOB_ID)))
                    .to_string(SqliteQueryBuilder),
            )
        });
        &SQL
    }

    pub(crate) fn write_schedule(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            write(
                SCHEDULES,
                [
                    IDENTITY_KEY,
                    JOB_ID,
                    KIND,
                    NAME,
                    ARGS,
                    DUE_TIME,
                    STATE,
                    LEASE_UNTIL,
                    CREATED_TIME,
                    UPDATED_TIME,
                ],
                10,
                true,
            )
        });
        &SQL
    }

    pub(crate) fn schedule_lease_read(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            schedule_select(&mut query);
            query
                .from(alias(SCHEDULES))
                .cond_where(merge(
                    expr(eq(IDENTITY_KEY)),
                    any([
                        all([eq(STATE), lte(DUE_TIME)]),
                        all([eq(STATE), lt(LEASE_UNTIL)]),
                    ]),
                ))
                .order_by(alias(DUE_TIME), SqlOrder::Asc)
                .order_by(alias(JOB_ID), SqlOrder::Asc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn read_schedules(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            schedule_select(&mut query);
            query
                .from(alias(SCHEDULES))
                .cond_where(eq(IDENTITY_KEY))
                .order_by(alias(DUE_TIME), SqlOrder::Asc)
                .order_by(alias(JOB_ID), SqlOrder::Asc);
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn read_schedule(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::select();
            schedule_select(&mut query);
            query
                .from(alias(SCHEDULES))
                .cond_where(all([eq(IDENTITY_KEY), eq(JOB_ID)]));
            pin_pk_autoindex(&query.build(SqliteQueryBuilder).0, SCHEDULES)
        });
        &SQL
    }

    pub(crate) fn write_schedule_state(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::update();
            query
                .table(alias(SCHEDULES))
                .value(alias(STATE), placeholder())
                .value(alias(UPDATED_TIME), placeholder())
                .value(alias(LEASE_UNTIL), placeholder())
                .cond_where(all([eq(IDENTITY_KEY), eq(JOB_ID), eq(STATE)]));
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn write_schedule_lease(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            let mut query = Query::update();
            query
                .table(alias(SCHEDULES))
                .value(alias(STATE), placeholder())
                .value(alias(UPDATED_TIME), placeholder())
                .value(alias(LEASE_UNTIL), placeholder())
                .cond_where(merge(
                    all([eq(IDENTITY_KEY), eq(JOB_ID)]),
                    any([
                        all([eq(STATE), lte(DUE_TIME)]),
                        all([eq(STATE), lt(LEASE_UNTIL)]),
                    ]),
                ));
            query.build(SqliteQueryBuilder).0
        });
        &SQL
    }

    pub(crate) fn create_schedules_state_index(self) -> &'static str {
        static SQL: LazyLock<String> = LazyLock::new(|| {
            Index::create()
                .name("ix__embedded_schedules__by_state_due")
                .table(alias(SCHEDULES))
                .col(alias(IDENTITY_KEY))
                .col(alias(STATE))
                .col(alias(DUE_TIME))
                .col(alias(LEASE_UNTIL))
                .to_string(SqliteQueryBuilder)
        });
        &SQL
    }

    pub(crate) fn schedule_next_state_due(self) -> &'static str {
        "SELECT MIN(\"due_time_ms\") FROM \"__embedded_schedules\" WHERE \"identity_key\" = ? AND \"state\" = ?"
    }

    pub(crate) fn schedule_next_state_lease(self) -> &'static str {
        "SELECT MIN(\"lease_until_ms\") FROM \"__embedded_schedules\" WHERE \"identity_key\" = ? AND \"state\" = ?"
    }

    pub(crate) fn clear_schedules(self) -> &'static str {
        static SQL: LazyLock<String> =
            LazyLock::new(|| delete_where(SCHEDULES, [eq(IDENTITY_KEY)]));
        &SQL
    }
}
