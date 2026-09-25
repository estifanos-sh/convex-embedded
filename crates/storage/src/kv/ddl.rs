//! The store's DDL read as table shapes, so the `CREATE` statement the SQL backend runs stays the
//! one description of every table's layout. It reads the forms the store writes:
//!
//! - `CREATE [TEMP] TABLE [IF NOT EXISTS] name ( column type [constraints], …, [PRIMARY KEY (…)] )`,
//!   a column's own `PRIMARY KEY` included;
//! - `CREATE [UNIQUE] INDEX [IF NOT EXISTS] name ON table (columns) [WHERE filter]`, with a filter
//!   of `column IS NOT NULL`, `column = 'text'` and `column <> 'text'` joined by `AND`;
//! - `DROP TABLE IF EXISTS name`.

use super::exec::Exec;
use super::reader::{Reader, Token};
use super::shape::{Affinity, Filter, Index, Shape, ROWID_COLUMN};
use crate::error::StorageError;

/// Carries out a DDL statement on the engine.
pub(crate) fn run(exec: &mut Exec<'_>, sql: &str) -> Result<(), StorageError> {
    let mut reader = Reader::new(sql);
    if reader.keyword("DROP") {
        reader.expect("TABLE")?;
        reader.expect("IF")?;
        reader.expect("EXISTS")?;
        let name = reader.name()?;
        let physical = exec.physical(&name);
        return exec.drop_table(&physical);
    }
    reader.expect("CREATE")?;
    reader.keyword("TEMP");
    let unique = reader.keyword("UNIQUE");
    if reader.keyword("TABLE") {
        return exec.create(&table(&mut reader)?);
    }
    reader.expect("INDEX")?;
    if reader.keyword("IF") {
        reader.expect("NOT")?;
        reader.expect("EXISTS")?;
    }
    let name = reader.name()?;
    reader.expect("ON")?;
    let table = reader.name()?;
    let columns = reader.names()?;
    let filter = if reader.keyword("WHERE") {
        filter(&mut reader)?
    } else {
        Vec::new()
    };
    exec.create_index(&table, &name, &columns, unique, filter)
}

/// The tables whose statements page by `rowid`, which the engine keeps as a hidden column: a write
/// that carries none takes one past the largest, so an upsert keeps its row's and a replace takes
/// a new one, as SQLite assigns them.
const ROWID: [&str; 1] = ["__embedded_origin"];

fn table(reader: &mut Reader) -> Result<Shape, StorageError> {
    if reader.keyword("IF") {
        reader.expect("NOT")?;
        reader.expect("EXISTS")?;
    }
    let name = reader.name()?;
    reader.token(&Token::Open)?;
    let mut columns = Vec::new();
    let mut types = Vec::new();
    let mut key = Vec::new();
    loop {
        if reader.keyword("PRIMARY") {
            reader.expect("KEY")?;
            key = reader.names()?;
        } else {
            let column = reader.name()?;
            types.push(match reader.peek() {
                Some(Token::Word(kind)) => Affinity::of(kind),
                _ => Affinity::Any,
            });
            let mut depth = 0usize;
            while let Some(token) = reader.peek() {
                match token {
                    Token::Comma | Token::Close if depth == 0 => break,
                    Token::Open => depth += 1,
                    Token::Close => depth -= 1,
                    Token::Word(word) if depth == 0 && word.eq_ignore_ascii_case("PRIMARY") => {
                        key = vec![column.clone()];
                    }
                    _ => {}
                }
                reader.at += 1;
            }
            columns.push(column);
        }
        match reader.next() {
            Some(Token::Comma) => {}
            Some(Token::Close) => break,
            _ => return Err(reader.refused()),
        }
    }
    let column = |name: &String| {
        columns
            .iter()
            .position(|held| held == name)
            .ok_or_else(|| reader.refused())
    };
    let key = key.iter().map(column).collect::<Result<Vec<_>, _>>()?;
    if key.is_empty() {
        return Err(reader.refused());
    }
    let mut indexes = Vec::<Index>::new();
    if ROWID.contains(&name.as_str()) {
        columns.push(ROWID_COLUMN.to_owned());
        types.push(Affinity::Integer);
        indexes.push(Index {
            name: ROWID_COLUMN.to_owned(),
            columns: vec![columns.len() - 1],
            unique: true,
            filter: Vec::new(),
        });
    }
    Ok(Shape {
        name,
        columns,
        types,
        key,
        indexes,
    })
}

fn filter(reader: &mut Reader) -> Result<Vec<Filter<String>>, StorageError> {
    let mut out = Vec::new();
    loop {
        let open = reader.peek() == Some(&Token::Open);
        if open {
            reader.at += 1;
        }
        let column = reader.name()?;
        let clause = if reader.keyword("IS") {
            reader.expect("NOT")?;
            reader.expect("NULL")?;
            Filter::NotNull(column)
        } else {
            let equal = match reader.next() {
                Some(Token::Other('=')) => true,
                Some(Token::Other('<')) if reader.next() == Some(Token::Other('>')) => false,
                _ => return Err(reader.refused()),
            };
            let Some(Token::Text(text)) = reader.next() else {
                return Err(reader.refused());
            };
            if equal {
                Filter::Equal(column, text)
            } else {
                Filter::NotEqual(column, text)
            }
        };
        out.push(clause);
        if open {
            reader.token(&Token::Close)?;
        }
        if !reader.keyword("AND") {
            break;
        }
    }
    if reader.peek().is_some() {
        return Err(reader.refused());
    }
    Ok(out)
}
