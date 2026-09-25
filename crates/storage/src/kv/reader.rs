//! The tokens of the store's SQL and a reader over them.

use crate::error::StorageError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Word(String),
    Text(String),
    Open,
    Close,
    Comma,
    Other(char),
}

pub(crate) fn tokens(sql: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(&next) = chars.peek() {
        match next {
            c if c.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                out.push(Token::Open);
            }
            ')' => {
                chars.next();
                out.push(Token::Close);
            }
            ',' => {
                chars.next();
                out.push(Token::Comma);
            }
            '"' | '\'' => {
                chars.next();
                let mut text = String::new();
                while let Some(c) = chars.next() {
                    if c == next {
                        if chars.peek() == Some(&next) {
                            chars.next();
                            text.push(c);
                            continue;
                        }
                        break;
                    }
                    text.push(c);
                }
                out.push(if next == '"' {
                    Token::Word(text)
                } else {
                    Token::Text(text)
                });
            }
            c if c.is_alphanumeric() || c == '_' || c == '.' => {
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_alphanumeric() || c == '_' || c == '.' {
                        word.push(c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push(Token::Word(word));
            }
            other => {
                chars.next();
                out.push(Token::Other(other));
            }
        }
    }
    out
}

pub(crate) struct Reader {
    tokens: Vec<Token>,
    pub(crate) at: usize,
    sql: String,
}

impl Reader {
    pub(crate) fn new(sql: &str) -> Self {
        Self {
            tokens: tokens(sql),
            at: 0,
            sql: sql.to_owned(),
        }
    }

    pub(crate) fn refused(&self) -> StorageError {
        StorageError::Unsatisfiable(format!(
            "no plan on the log-structured engine reads: {}",
            self.sql
        ))
    }

    pub(crate) fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    pub(crate) fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    /// Takes the keyword when it is next, ignoring case.
    pub(crate) fn keyword(&mut self, keyword: &str) -> bool {
        if matches!(self.peek(), Some(Token::Word(word)) if word.eq_ignore_ascii_case(keyword)) {
            self.at += 1;
            return true;
        }
        false
    }

    pub(crate) fn expect(&mut self, keyword: &str) -> Result<(), StorageError> {
        if self.keyword(keyword) {
            Ok(())
        } else {
            Err(self.refused())
        }
    }

    pub(crate) fn name(&mut self) -> Result<String, StorageError> {
        match self.next() {
            Some(Token::Word(word)) => Ok(word
                .strip_prefix("temp.")
                .map_or_else(|| word.clone(), str::to_owned)),
            _ => Err(self.refused()),
        }
    }

    pub(crate) fn token(&mut self, token: &Token) -> Result<(), StorageError> {
        if self.next().as_ref() == Some(token) {
            Ok(())
        } else {
            Err(self.refused())
        }
    }

    /// `( name, name, … )`
    pub(crate) fn names(&mut self) -> Result<Vec<String>, StorageError> {
        self.token(&Token::Open)?;
        let mut out = vec![self.name()?];
        while self.peek() == Some(&Token::Comma) {
            self.at += 1;
            out.push(self.name()?);
        }
        self.token(&Token::Close)?;
        Ok(out)
    }

    /// Whether the token after the next one opens a parenthesis, as a function call's does.
    pub(crate) fn follows_open(&self) -> bool {
        self.tokens.get(self.at + 1) == Some(&Token::Open)
    }

    /// Whether every token was read.
    pub(crate) fn done(&self) -> bool {
        self.at >= self.tokens.len()
    }
}
