use crate::cell::Value;

use super::exec::Direction;
use super::reader::{Reader, Token};
use super::sql::{Aggregate, Arg, Assign, Cond, Conflict, Expr, Op, Output, Set, Statement, Where};
use crate::error::StorageError;

/// Reads one statement of the subset, numbering its `?` parameters in order.
pub(crate) struct Parser {
    pub(crate) reader: Reader,
    params: usize,
}

impl Parser {
    pub(crate) fn new(sql: &str) -> Self {
        Self {
            reader: Reader::new(sql),
            params: 0,
        }
    }

    pub(crate) fn arg(&mut self) -> Result<Arg, StorageError> {
        match self.reader.next() {
            Some(Token::Other('?')) => {
                self.params += 1;
                Ok(Arg::Param(self.params - 1))
            }
            Some(Token::Text(text)) => Ok(Arg::Literal(Value::build_text(text))),
            Some(Token::Other('-')) => match self.reader.next() {
                Some(Token::Word(word)) => {
                    number(&format!("-{word}")).ok_or_else(|| self.reader.refused())
                }
                _ => Err(self.reader.refused()),
            },
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("NULL") => {
                Ok(Arg::Literal(Value::Null))
            }
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("X") => match self.reader.next() {
                Some(Token::Text(hex)) => decode_hex(&hex)
                    .map(|bytes| Arg::Literal(Value::Blob(bytes)))
                    .ok_or_else(|| self.reader.refused()),
                _ => Err(self.reader.refused()),
            },
            Some(Token::Word(word)) => number(&word).ok_or_else(|| self.reader.refused()),
            _ => Err(self.reader.refused()),
        }
    }

    /// A column name, reading `excluded."name"` as `excluded.name`.
    fn column(&mut self) -> Result<String, StorageError> {
        let name = self.reader.name()?;
        if name.ends_with('.') {
            return Ok(format!("{name}{}", self.reader.name()?));
        }
        Ok(name)
    }

    pub(crate) fn index(&mut self) -> Result<Option<String>, StorageError> {
        if self.reader.keyword("INDEXED") {
            self.reader.expect("BY")?;
            return Ok(Some(self.reader.name()?));
        }
        Ok(None)
    }

    fn list(&mut self) -> Result<Vec<Arg>, StorageError> {
        self.reader.token(&Token::Open)?;
        let mut list = vec![self.arg()?];
        while self.reader.peek() == Some(&Token::Comma) {
            self.reader.at += 1;
            list.push(self.arg()?);
        }
        self.reader.token(&Token::Close)?;
        Ok(list)
    }

    fn cond(&mut self) -> Result<Cond, StorageError> {
        let column = self.column()?;
        if self.reader.keyword("NOT") {
            self.reader.expect("IN")?;
            return Ok(Cond::listed(column, Op::NotIn, self.list()?));
        }
        if self.reader.keyword("IN") {
            return Ok(Cond::listed(column, Op::In, self.list()?));
        }
        if self.reader.keyword("IS") {
            let op = if self.reader.keyword("NOT") {
                Op::NotNull
            } else {
                Op::Null
            };
            self.reader.expect("NULL")?;
            return Ok(Cond::new(column, op, None));
        }
        let op = match self.reader.next() {
            Some(Token::Other('=')) => Op::Eq,
            Some(Token::Other('<')) => match self.reader.peek() {
                Some(Token::Other('=')) => {
                    self.reader.at += 1;
                    Op::Le
                }
                Some(Token::Other('>')) => {
                    self.reader.at += 1;
                    Op::Ne
                }
                _ => Op::Lt,
            },
            Some(Token::Other('>')) => {
                if self.reader.peek() == Some(&Token::Other('=')) {
                    self.reader.at += 1;
                    Op::Ge
                } else {
                    Op::Gt
                }
            }
            _ => return Err(self.reader.refused()),
        };
        Ok(Cond::new(column, op, Some(self.arg()?)))
    }

    fn expr(&mut self) -> Result<Expr, StorageError> {
        let mut terms = vec![self.term()?];
        while self.reader.keyword("OR") {
            terms.push(self.term()?);
        }
        Ok(if terms.len() == 1 {
            terms.remove(0)
        } else {
            Expr::Or(terms)
        })
    }

    fn term(&mut self) -> Result<Expr, StorageError> {
        let mut factors = vec![self.factor()?];
        while self.reader.keyword("AND") {
            factors.push(self.factor()?);
        }
        Ok(if factors.len() == 1 {
            factors.remove(0)
        } else {
            Expr::And(factors)
        })
    }

    fn factor(&mut self) -> Result<Expr, StorageError> {
        if self.reader.peek() == Some(&Token::Open) {
            self.reader.at += 1;
            let expr = self.expr()?;
            self.reader.token(&Token::Close)?;
            return Ok(expr);
        }
        Ok(Expr::Cond(self.cond()?))
    }

    pub(crate) fn filter(&mut self) -> Result<Where, StorageError> {
        if !self.reader.keyword("WHERE") {
            return Ok(Where::default());
        }
        Ok(Where::new(self.expr()?))
    }

    fn aggregate(&mut self) -> Result<Option<Aggregate>, StorageError> {
        let function = match self.reader.peek() {
            Some(Token::Word(word)) if self.reader.follows_open() => word.to_ascii_uppercase(),
            _ => return Ok(None),
        };
        let aggregate = match function.as_str() {
            "MAX" | "MIN" => {
                self.reader.at += 1;
                let column = self.reader.names()?;
                let [column] =
                    <[String; 1]>::try_from(column).map_err(|_| self.reader.refused())?;
                if function == "MAX" {
                    Aggregate::Max(column)
                } else {
                    Aggregate::Min(column)
                }
            }
            "COUNT" => {
                self.reader.at += 1;
                self.reader.token(&Token::Open)?;
                self.reader.token(&Token::Other('*'))?;
                self.reader.token(&Token::Close)?;
                Aggregate::Count
            }
            _ => return Ok(None),
        };
        Ok(Some(aggregate))
    }

    fn output(&mut self) -> Result<Output, StorageError> {
        if let Some(aggregate) = self.aggregate()? {
            return Ok(Output::Aggregate(aggregate, None));
        }
        if matches!(self.reader.peek(), Some(Token::Word(word)) if word.eq_ignore_ascii_case("COALESCE"))
            && self.reader.follows_open()
        {
            self.reader.at += 1;
            self.reader.token(&Token::Open)?;
            let aggregate = self.aggregate()?.ok_or_else(|| self.reader.refused())?;
            self.reader.token(&Token::Comma)?;
            let Arg::Literal(default) = self.arg()? else {
                return Err(self.reader.refused());
            };
            self.reader.token(&Token::Close)?;
            return Ok(Output::Aggregate(aggregate, Some(default)));
        }
        if self.reader.peek() == Some(&Token::Other('*')) {
            self.reader.at += 1;
            return Ok(Output::All);
        }
        Ok(match self.reader.peek() {
            Some(Token::Word(word)) if word.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
                let Arg::Literal(value) = self.arg()? else {
                    return Err(self.reader.refused());
                };
                Output::Literal(value)
            }
            _ => Output::Column(self.reader.name()?),
        })
    }

    pub(crate) fn select(&mut self) -> Result<Statement, StorageError> {
        let distinct = self.reader.keyword("DISTINCT");
        let mut outputs = Vec::new();
        loop {
            outputs.push(self.output()?);
            if self.reader.keyword("AS") {
                self.reader.name()?;
            }
            if self.reader.peek() != Some(&Token::Comma) {
                break;
            }
            self.reader.at += 1;
        }
        self.reader.expect("FROM")?;
        let table = self.reader.name()?;
        let index = self.index()?;
        let filter = self.filter()?;
        let mut order = Vec::new();
        if self.reader.keyword("ORDER") {
            self.reader.expect("BY")?;
            loop {
                let column = self.reader.name()?;
                let direction = if self.reader.keyword("DESC") {
                    Direction::Desc
                } else {
                    self.reader.keyword("ASC");
                    Direction::Asc
                };
                order.push((column, direction));
                if self.reader.peek() != Some(&Token::Comma) {
                    break;
                }
                self.reader.at += 1;
            }
        }
        let limit = if self.reader.keyword("LIMIT") {
            Some(self.arg()?)
        } else {
            None
        };
        Ok(Statement::Select {
            table,
            index,
            distinct,
            outputs,
            filter,
            order,
            limit,
        })
    }

    pub(crate) fn insert(&mut self, mut conflict: Conflict) -> Result<Statement, StorageError> {
        self.reader.expect("INTO")?;
        let table = self.reader.name()?;
        let columns = self.reader.names()?;
        self.reader.expect("VALUES")?;
        let mut rows = Vec::new();
        loop {
            let row = self.list()?;
            if row.len() != columns.len() {
                return Err(self.reader.refused());
            }
            rows.push(row);
            if self.reader.peek() != Some(&Token::Comma) {
                break;
            }
            self.reader.at += 1;
        }
        if self.reader.keyword("ON") {
            self.reader.expect("CONFLICT")?;
            if self.reader.peek() == Some(&Token::Open) {
                self.reader.names()?;
            }
            self.reader.expect("DO")?;
            conflict = if self.reader.keyword("NOTHING") {
                Conflict::Ignore
            } else {
                self.reader.expect("UPDATE")?;
                self.reader.expect("SET")?;
                let mut sets = Vec::new();
                loop {
                    let column = self.column()?;
                    self.reader.token(&Token::Other('='))?;
                    let set = match self.reader.peek() {
                        Some(Token::Word(word)) if word.starts_with("excluded.") => {
                            let source = self.column()?;
                            let source = source
                                .strip_prefix("excluded.")
                                .unwrap_or_default()
                                .to_owned();
                            Set::Excluded(column, source)
                        }
                        _ => Set::Value(column, self.arg()?),
                    };
                    sets.push(set);
                    if self.reader.peek() != Some(&Token::Comma) {
                        break;
                    }
                    self.reader.at += 1;
                }
                Conflict::Update(sets)
            };
        }
        Ok(Statement::Insert {
            table,
            columns,
            rows,
            conflict,
        })
    }

    pub(crate) fn update(&mut self) -> Result<Statement, StorageError> {
        let table = self.reader.name()?;
        let index = self.index()?;
        self.reader.expect("SET")?;
        let mut sets = Vec::new();
        loop {
            let column = self.column()?;
            self.reader.token(&Token::Other('='))?;
            let named = matches!(self.reader.peek(), Some(Token::Word(word))
                if !word.eq_ignore_ascii_case("NULL")
                    && !word.eq_ignore_ascii_case("X")
                    && !word.starts_with(|c: char| c.is_ascii_digit()));
            let assigned = if named {
                let source = self.column()?;
                let negative = match self.reader.next() {
                    Some(Token::Other('+')) => false,
                    Some(Token::Other('-')) => true,
                    _ => return Err(self.reader.refused()),
                };
                Assign::Offset(source, negative, self.arg()?)
            } else {
                Assign::Value(self.arg()?)
            };
            sets.push((column, assigned));
            if self.reader.peek() != Some(&Token::Comma) {
                break;
            }
            self.reader.at += 1;
        }
        let filter = self.filter()?;
        Ok(Statement::Update {
            table,
            index,
            sets,
            filter,
        })
    }
}

fn number(word: &str) -> Option<Arg> {
    if let Ok(int) = word.parse::<i64>() {
        return Some(Arg::Literal(Value::from_i64(int)));
    }
    word.parse::<f64>()
        .ok()
        .map(|real| Arg::Literal(Value::from_f64(real)))
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}
