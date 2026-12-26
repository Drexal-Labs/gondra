// Chumsky returns its concrete diagnostic type from parser combinators.
#![allow(clippy::result_large_err)]
use std::fmt;

use chumsky::{prelude::*, Stream};

use super::ast::*;
use super::diagnostic;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Token {
    Name(String),
    Number(String),
    String(String),
    Symbol(char),
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(s) | Self::Number(s) => write!(f, "{s}"),
            Self::String(_) => write!(f, "string literal"),
            Self::Symbol(c) => write!(f, "{c}"),
        }
    }
}

fn lexer() -> impl Parser<char, Vec<(Token, Span)>, Error = Simple<char>> {
    let name = filter(|c: &char| c.is_ascii_alphabetic())
        .then(filter(|c: &char| c.is_ascii_alphanumeric() || *c == '_').repeated())
        .map(|(first, rest)| Token::Name(std::iter::once(first).chain(rest).collect()));
    let digits = filter(|c: &char| c.is_ascii_digit()).repeated().at_least(1);
    let number = just('-')
        .repeated()
        .at_most(1)
        .chain::<char, _, _>(digits)
        .chain::<char, _, _>(
            just('.')
                .chain(digits)
                .or_not()
                .map(Option::unwrap_or_default),
        )
        .collect::<String>()
        .map(Token::Number);
    let escaped = just('\\').chain(any()).collect::<String>();
    let unescaped = filter(|c: &char| *c != '"' && *c != '\\' && *c >= ' ').map(|c| c.to_string());
    let string = escaped
        .or(unescaped)
        .repeated()
        .delimited_by(just('"'), just('"'))
        .try_map(|parts, span| {
            serde_json::from_str(&format!("\"{}\"", parts.concat()))
                .map(Token::String)
                .map_err(|err| Simple::custom(span, format!("invalid string literal ({err})")))
        });
    let symbol = one_of("{}()[]?,@=:").map(Token::Symbol);
    let trivia = filter(|c: &char| c.is_whitespace())
        .ignored()
        .or(just('/')
            .then(just('/'))
            .then(filter(|c: &char| *c != '\n').repeated())
            .ignored())
        .repeated();
    let token = choice((name, string, number, symbol)).map_with_span(|token, span| (token, span));
    trivia
        .ignore_then(token.then_ignore(trivia).repeated())
        .then_ignore(end())
}

fn parser() -> impl Parser<Token, Vec<Declaration>, Error = Simple<Token>> {
    let ident =
        select! { Token::Name(s) => s }.map_with_span(|value, span| Located { value, span });
    let sym = |c| just(Token::Symbol(c));
    let keyword = |s: &str| just(Token::Name(s.to_owned()));
    let string = select! { Token::String(s) => s };
    let args = string.or_not().delimited_by(sym('('), sym(')'));
    let value = choice((
        string.map(Value::String),
        select! { Token::Number(n) => Value::Number(n) },
        ident.then(args.or_not()).map(|(name, args)| match args {
            Some(arg) => Value::Call(name.value, arg),
            None => Value::Name(name.value),
        }),
    ))
    .map_with_span(|value, span| Located { value, span });
    let setting = ident.then_ignore(sym('=')).then(value.clone());
    let generator = keyword("generator")
        .ignore_then(ident)
        .then(setting.clone().repeated().delimited_by(sym('{'), sym('}')))
        .map(|(name, settings)| Declaration::Generator(name, settings));
    let datasource = keyword("datasource")
        .ignore_then(ident)
        .then(setting.repeated().delimited_by(sym('{'), sym('}')))
        .map(|(name, settings)| Declaration::Datasource(name, settings));
    let names = ident
        .separated_by(sym(','))
        .at_least(1)
        .delimited_by(sym('['), sym(']'));
    let keys = ident
        .then_ignore(sym(':'))
        .then(
            names
                .clone()
                .map(Argument::Fields)
                .or(ident.map(Argument::Action)),
        )
        .separated_by(sym(','))
        .at_least(1);
    let named = string
        .then_ignore(sym(','))
        .or_not()
        .then(keys)
        .map_with_span(|(label, arguments), span| Located {
            value: Value::Named(label, arguments),
            span,
        });
    let attribute = sym('@')
        .ignore_then(ident)
        .then(named.or(value).delimited_by(sym('('), sym(')')).or_not())
        .map(|(name, argument)| Attribute { name, argument });
    let index = sym('@')
        .then(sym('@'))
        .ignore_then(ident)
        .then(
            names
                .then(
                    sym(',')
                        .ignore_then(keyword("where"))
                        .ignore_then(sym(':'))
                        .ignore_then(ident)
                        .or_not(),
                )
                .delimited_by(sym('('), sym(')')),
        )
        .map(|(name, (fields, predicate))| Member::Index(name, fields, predicate.map(|p| p.value)));
    let mapping = sym('@')
        .then(sym('@'))
        .ignore_then(keyword("map"))
        .ignore_then(
            string
                .map_with_span(|value, span| Located { value, span })
                .delimited_by(sym('('), sym(')')),
        )
        .map(Member::Map);
    let suffix = sym('?')
        .to((true, false))
        .or(sym('[').then_ignore(sym(']')).to((false, true)))
        .or_not();
    let field = ident
        .then(ident)
        .then(suffix)
        .then(attribute.repeated())
        .map(|(((name, kind), suffix), attributes)| {
            let (nullable, list) = suffix.unwrap_or_default();
            AstField {
                name,
                kind,
                nullable,
                list,
                attributes,
            }
        });
    let model = keyword("model")
        .ignore_then(ident)
        .then(
            mapping
                .or(index)
                .or(field.map(Member::Field))
                .repeated()
                .delimited_by(sym('{'), sym('}')),
        )
        .map(|(name, fields)| Declaration::Model(name, fields));
    let enumeration = keyword("enum")
        .ignore_then(ident)
        .then(
            ident
                .repeated()
                .at_least(1)
                .delimited_by(sym('{'), sym('}')),
        )
        .map(|(name, values)| Declaration::Enum(name, values));
    choice((model, datasource, enumeration, generator))
        .repeated()
        .then_ignore(end())
}

fn report<T: fmt::Display + Eq + std::hash::Hash>(source: &str, errors: Vec<Simple<T>>) -> String {
    errors
        .iter()
        .map(|error| {
            let message = match error.reason() {
                chumsky::error::SimpleReason::Custom(message) => message.to_owned(),
                _ => match error.found() {
                    Some(found) => format!("unexpected token `{found}`"),
                    None => "unexpected end of schema".to_owned(),
                },
            };
            diagnostic(source, error.span(), &message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn parse(source: &str) -> Result<Vec<Declaration>, String> {
    let length = source.chars().count();
    let input = Stream::from_iter(
        length..length,
        source.chars().enumerate().map(|(i, c)| (c, i..i + 1)),
    );
    let tokens = lexer().parse(input).map_err(|e| report(source, e))?;
    parser()
        .parse(Stream::from_iter(length..length, tokens.into_iter()))
        .map_err(|e| report(source, e))
}
