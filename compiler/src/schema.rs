//! Schema syntax, validation and the deterministic IR consumed by both generators.
mod ast;
mod relations;
mod syntax;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use ariadne::{Config, Label, Report, ReportKind, Source};
use serde::{Deserialize, Serialize};

use ast::{AstField, Declaration, Located, Member, Value};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Schema {
    pub datasource_env: String,
    pub models: Vec<Model>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enums: Vec<Enum>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<Index>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<Relation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: String,
    pub nullable: bool,
    pub list: bool,
    pub id: bool,
    pub unique: bool,
    /// Canonical schema spelling. String literals retain their JSON quoting.
    pub default: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Enum {
    pub name: String,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Index {
    pub fields: Vec<String>,
    pub unique: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Relation {
    pub name: String,
    pub target: String,
    pub fields: Vec<String>,
    pub references: Vec<String>,
    pub list: bool,
    pub nullable: bool,
}

pub fn is_scalar(kind: &str) -> bool {
    matches!(
        kind,
        "String"
            | "UUID"
            | "Int"
            | "BigInt"
            | "Float"
            | "Boolean"
            | "DateTime"
            | "Decimal"
            | "JSON"
    )
}

pub fn snake_case(name: &str) -> String {
    let mut result = String::with_capacity(name.len());
    let mut previous = None::<char>;
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_uppercase()
            && previous.is_some_and(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || (c.is_ascii_uppercase()
                        && chars.peek().is_some_and(char::is_ascii_lowercase))
            })
        {
            result.push('_');
        }
        result.push(ch.to_ascii_lowercase());
        previous = Some(ch);
    }
    result
}

fn diagnostic(source: &str, span: Range<usize>, message: &str) -> String {
    // Both Chumsky's input and Ariadne use Unicode scalar offsets.
    let mut rendered = Vec::new();
    let report = Report::build(ReportKind::Error, ("schema", span.clone()))
        .with_config(Config::default().with_color(false))
        .with_message(message)
        .with_label(Label::new(("schema", span)).with_message(message))
        .finish();
    report
        .write(("schema", Source::from(source)), &mut rendered)
        .expect("writing to memory");
    String::from_utf8(rendered).expect("Ariadne emits UTF-8")
}

fn canonical_default(kind: &str, value: &Value, enums: &[Enum]) -> Option<String> {
    match value {
        Value::String(s) if kind == "String" && !s.contains('\0') => serde_json::to_string(s).ok(),
        Value::String(s)
            if kind == "JSON" && serde_json::from_str::<serde_json::Value>(s).is_ok() =>
        {
            serde_json::to_string(s).ok()
        }
        Value::Name(label)
            if enums
                .iter()
                .any(|item| item.name == kind && item.values.contains(label)) =>
        {
            Some(label.clone())
        }
        Value::Number(n) => {
            let valid = match kind {
                "Decimal" => n.trim_start_matches('-').split_once('.').map_or(
                    n.trim_start_matches('-').len() <= 131072,
                    |(integral, fractional)| integral.len() <= 131072 && fractional.len() <= 16383,
                ),
                "Int" => n.parse::<i32>().is_ok(),
                "BigInt" => n.parse::<i64>().is_ok(),
                "Float" => n.parse::<f64>().is_ok_and(f64::is_finite),
                _ => false,
            };
            valid.then(|| n.to_string())
        }
        Value::Name(n) if kind == "Boolean" && matches!(n.as_str(), "true" | "false") => {
            Some(n.clone())
        }
        Value::Call(n, None)
            if (n == "uuid" && matches!(kind, "String" | "UUID"))
                || (n == "now" && kind == "DateTime") =>
        {
            Some(format!("{n}()"))
        }
        _ => None,
    }
}

fn validate_name(
    source: &str,
    name: &Located<String>,
    names: &mut HashSet<String>,
) -> Result<String, String> {
    let db_name = snake_case(&name.value);
    if db_name.len() > 63 {
        return Err(diagnostic(
            source,
            name.span.clone(),
            "PostgreSQL identifiers are limited to 63 bytes",
        ));
    }
    if !names.insert(db_name.clone()) {
        return Err(diagnostic(
            source,
            name.span.clone(),
            &format!("duplicate PostgreSQL identifier `{db_name}`"),
        ));
    }
    Ok(db_name)
}

fn validate_field(source: &str, ast: AstField, enums: &[Enum]) -> Result<Field, String> {
    if !is_scalar(&ast.kind.value) && !enums.iter().any(|item| item.name == ast.kind.value) {
        return Err(diagnostic(
            source,
            ast.kind.span,
            &format!("unknown field type `{}`", ast.kind.value),
        ));
    }
    if matches!(
        snake_case(&ast.name.value).as_str(),
        "ctid" | "tableoid" | "xmin" | "xmax" | "cmin" | "cmax"
    ) {
        return Err(diagnostic(
            source,
            ast.name.span,
            "field conflicts with a PostgreSQL system column",
        ));
    }
    let mut field = Field {
        name: ast.name.value,
        kind: ast.kind.value,
        nullable: ast.nullable,
        list: ast.list,
        id: false,
        unique: false,
        default: None,
    };
    let mut seen = HashSet::new();
    for attr in ast.attributes {
        let name = attr.name.value.as_str();
        if !seen.insert(attr.name.value.clone()) {
            return Err(diagnostic(
                source,
                attr.name.span,
                &format!("duplicate @{name} attribute"),
            ));
        }
        match (name, attr.argument) {
            ("id", None) if field.nullable || field.list => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    "primary keys must be required scalar fields",
                ))
            }
            ("id", None) => field.id = true,
            ("unique", None) => field.unique = true,
            ("default", Some(_)) if field.list => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    "array defaults are unsupported",
                ))
            }
            ("default", Some(arg)) => {
                field.default = Some(
                    canonical_default(&field.kind, &arg.value, enums).ok_or_else(|| {
                        diagnostic(
                            source,
                            arg.span,
                            &format!("invalid default for type {}", field.kind),
                        )
                    })?,
                );
            }
            ("id" | "unique", Some(_)) => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    &format!("@{name} takes no argument"),
                ))
            }
            ("default", None) => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    "@default requires a value in parentheses",
                ))
            }
            _ => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    &format!("unknown attribute @{name}"),
                ))
            }
        }
    }
    Ok(field)
}

fn datasource(
    source: &str,
    name: &Located<String>,
    settings: Vec<(Located<String>, Located<Value>)>,
) -> Result<String, String> {
    let mut keys = HashSet::new();
    let mut environment = None;
    for (key, value) in settings {
        if !keys.insert(key.value.clone()) {
            return Err(diagnostic(
                source,
                key.span,
                &format!("duplicate datasource setting `{}`", key.value),
            ));
        }
        match (key.value.as_str(), value.value) {
            ("provider", Value::String(s)) if s == "postgresql" => (),
            ("provider", _) => {
                return Err(diagnostic(
                    source,
                    value.span,
                    "provider must be \"postgresql\"",
                ))
            }
            ("url", Value::Call(f, Some(s)))
                if f == "env"
                    && !s.is_empty()
                    && s.chars().enumerate().all(|(i, c)| {
                        c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                    }) =>
            {
                environment = Some(s)
            }
            ("url", _) => {
                return Err(diagnostic(
                    source,
                    value.span,
                    "url must use env(\"VARIABLE_NAME\")",
                ))
            }
            _ => {
                return Err(diagnostic(
                    source,
                    key.span,
                    &format!("unknown datasource setting `{}`", key.value),
                ))
            }
        }
    }
    if !keys.contains("provider") || environment.is_none() {
        return Err(diagnostic(
            source,
            name.span.clone(),
            "datasource requires provider and url settings",
        ));
    }
    Ok(environment.unwrap())
}

pub fn parse(source: &str) -> Result<Schema, String> {
    let declarations = syntax::parse(source)?;
    let mut environment = None;
    let mut names = HashSet::new();
    let mut model_names = HashSet::new();
    let mut enums = Vec::new();
    let mut definitions = Vec::new();
    let mut locations = HashMap::new();
    for declaration in declarations {
        match declaration {
            Declaration::Datasource(name, settings) => {
                if environment.is_some() {
                    return Err(diagnostic(
                        source,
                        name.span,
                        "only one datasource is allowed",
                    ));
                }
                environment = Some(datasource(source, &name, settings)?);
            }
            Declaration::Model(name, members) => {
                type_name(source, &name, &mut names)?;
                model_names.insert(name.value.clone());
                definitions.push((name, members));
            }
            Declaration::Enum(name, labels) => {
                type_name(source, &name, &mut names)?;
                let mut values = Vec::new();
                for label in labels {
                    if label.value.len() > 63 || values.contains(&label.value) {
                        return Err(diagnostic(
                            source,
                            label.span,
                            "enum labels must be distinct and at most 63 bytes",
                        ));
                    }
                    values.push(label.value);
                }
                enums.push(Enum {
                    name: name.value,
                    values,
                });
            }
        }
    }
    let mut models = Vec::new();
    for (name, members) in definitions {
        let mut model = Model {
            name: name.value,
            fields: Vec::new(),
            indexes: Vec::new(),
            relations: Vec::new(),
        };
        let mut field_names = HashSet::new();
        locations.insert((model.name.clone(), String::new()), name.span.clone());
        for member in members {
            match member {
                Member::Field(field) => {
                    validate_name(source, &field.name, &mut field_names)?;
                    locations.insert(
                        (model.name.clone(), field.name.value.clone()),
                        field.name.span.clone(),
                    );
                    if model_names.contains(&field.kind.value) {
                        model.relations.push(relations::relation(source, field)?);
                    } else {
                        model.fields.push(validate_field(source, field, &enums)?);
                    }
                }
                Member::Index(kind, fields) => {
                    let unique = match kind.value.as_str() {
                        "index" => false,
                        "unique" => true,
                        _ => {
                            return Err(diagnostic(
                                source,
                                kind.span,
                                "expected @@index or @@unique",
                            ))
                        }
                    };
                    model.indexes.push(Index {
                        fields: fields.into_iter().map(|f| f.value).collect(),
                        unique,
                    });
                }
            }
        }
        if model.fields.iter().filter(|field| field.id).count() != 1 {
            return Err(diagnostic(
                source,
                name.span,
                "model requires exactly one @id field",
            ));
        }
        models.push(model);
    }
    if models.is_empty() {
        return Err(diagnostic(
            source,
            0..0,
            "schema requires at least one model",
        ));
    }
    let schema = Schema {
        datasource_env: environment.unwrap_or_else(|| "DATABASE_URL".to_owned()),
        models,
        enums,
    };
    relations::validate(source, &schema, &locations)?;
    Ok(schema)
}

fn type_name(
    source: &str,
    name: &Located<String>,
    names: &mut HashSet<String>,
) -> Result<(), String> {
    validate_name(source, name, names)?;
    if is_scalar(&name.value) {
        return Err(diagnostic(
            source,
            name.span.clone(),
            "type name conflicts with a built-in scalar",
        ));
    }
    Ok(())
}
