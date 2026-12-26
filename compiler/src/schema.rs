//! Schema syntax, validation and the deterministic IR consumed by both generators.
mod ast;
mod cycles;
mod redact;
mod relations;
pub use redact::redact_credentials;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator_output: Option<String>,
    pub models: Vec<Model>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enums: Vec<Enum>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Model {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapped: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub primary_key: Vec<String>,
    pub name: String,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<Index>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<Relation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapped: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub updated_at: bool,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub predicate: Option<String>,
    pub fields: Vec<String>,
    pub unique: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Relation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_delete: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_update: Option<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<Join>,
    pub name: String,
    pub target: String,
    pub fields: Vec<String>,
    pub references: Vec<String>,
    pub list: bool,
    pub nullable: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Action {
    Cascade,
    Restrict,
    SetNull,
    SetDefault,
    NoAction,
}
impl Action {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Cascade => "CASCADE",
            Self::Restrict => "RESTRICT",
            Self::SetNull => "SET NULL",
            Self::SetDefault => "SET DEFAULT",
            Self::NoAction => "NO ACTION",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Join {
    pub table: String,
    pub local_column: String,
    pub target_column: String,
}

impl Model {
    pub fn db_name(&self) -> String {
        self.mapped
            .clone()
            .unwrap_or_else(|| snake_case(&self.name))
    }
    pub fn primary_fields(&self) -> Vec<&Field> {
        if self.primary_key.is_empty() {
            self.fields.iter().filter(|f| f.id).collect()
        } else {
            self.primary_key
                .iter()
                .filter_map(|name| self.fields.iter().find(|f| f.name == *name))
                .collect()
        }
    }
}
impl Field {
    pub fn db_name(&self) -> String {
        self.mapped
            .clone()
            .unwrap_or_else(|| snake_case(&self.name))
    }
}

fn mapped_name(source: &str, loc: Located<String>) -> Result<String, String> {
    if loc.value.is_empty() || loc.value.len() > 63 || loc.value.contains('\0') {
        return Err(diagnostic(
            source,
            loc.span,
            "database identifiers must be 1–63 UTF-8 bytes without NUL",
        ));
    }
    Ok(loc.value)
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
    let masked = redact::diagnostic_source(source);
    report
        .write(("schema", Source::from(masked.as_str())), &mut rendered)
        .expect("writing to memory");
    redact_credentials(&String::from_utf8(rendered).expect("Ariadne emits UTF-8"))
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
    let mut field = Field {
        mapped: None,
        updated_at: false,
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
            (
                "map",
                Some(Located {
                    value: Value::String(value),
                    span,
                }),
            ) => field.mapped = Some(mapped_name(source, Located { value, span })?),
            ("updatedAt", None) if field.kind == "DateTime" && !field.list && !field.nullable => {
                field.updated_at = true
            }
            ("updatedAt", _) => {
                return Err(diagnostic(
                    source,
                    attr.name.span,
                    "@updatedAt requires a required DateTime field",
                ))
            }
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
    if field.updated_at {
        if field.default.as_deref().is_some_and(|v| v != "now()") {
            return Err(diagnostic(
                source,
                ast.name.span,
                "@updatedAt requires a now() default",
            ));
        }
        field.default = Some("now()".into());
    }
    if matches!(
        field.db_name().as_str(),
        "ctid" | "tableoid" | "xmin" | "xmax" | "cmin" | "cmax"
    ) {
        return Err(diagnostic(
            source,
            ast.name.span,
            "field conflicts with a PostgreSQL system column",
        ));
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
    let mut generator = None;
    let mut model_names = HashSet::new();
    let mut enums = Vec::new();
    let mut definitions = Vec::new();
    let mut locations = HashMap::new();
    for declaration in declarations {
        match declaration {
            Declaration::Generator(name, settings) => {
                if generator.is_some() {
                    return Err(diagnostic(
                        source,
                        name.span,
                        "only one generator is allowed",
                    ));
                }
                let mut provider = false;
                let mut output = None;
                for (key, val) in settings {
                    match (key.value.as_str(), val.value) {
                        ("provider", Value::String(v)) if v == "gondra-client" && !provider => {
                            provider = true
                        }
                        ("output", Value::String(v))
                            if output.is_none() && !v.is_empty() && !v.contains('\0') =>
                        {
                            output = Some(v)
                        }
                        _ => {
                            return Err(diagnostic(
                                source,
                                key.span,
                                "invalid or duplicated generator setting",
                            ))
                        }
                    }
                }
                if !provider {
                    return Err(diagnostic(
                        source,
                        name.span,
                        "generator requires provider = \"gondra-client\"",
                    ));
                }
                generator = Some(output);
            }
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
            mapped: None,
            primary_key: Vec::new(),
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
                Member::Map(loc) => {
                    if model.mapped.is_some() {
                        return Err(diagnostic(source, loc.span, "duplicate @@map"));
                    }
                    model.mapped = Some(mapped_name(source, loc)?);
                }
                Member::Index(kind, fields, predicate) => {
                    if kind.value == "id" {
                        if !model.primary_key.is_empty() || predicate.is_some() || fields.len() < 2
                        {
                            return Err(diagnostic(
                                source,
                                kind.span,
                                "@@id requires at least two columns, once per model",
                            ));
                        }
                        model.primary_key = fields.into_iter().map(|f| f.value).collect();
                        continue;
                    }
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
                        predicate,
                        fields: fields.into_iter().map(|f| f.value).collect(),
                        unique,
                    });
                }
            }
        }
        let mut physical = HashSet::new();
        for f in &model.fields {
            if !physical.insert(f.db_name()) {
                return Err(diagnostic(
                    source,
                    name.span,
                    "duplicate mapped database column",
                ));
            }
        }
        if !model.primary_key.is_empty()
            && (model.primary_fields().len() != model.primary_key.len()
                || model.primary_key.iter().collect::<HashSet<_>>().len()
                    != model.primary_key.len()
                || model.primary_fields().iter().any(|f| f.nullable || f.list))
        {
            return Err(diagnostic(
                source,
                name.span,
                "composite primary key requires distinct required scalar fields",
            ));
        }
        if model.fields.iter().filter(|field| field.id).count()
            + usize::from(!model.primary_key.is_empty())
            != 1
        {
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
    let mut schema = Schema {
        generator_output: generator.flatten(),
        datasource_env: environment.unwrap_or_else(|| "DATABASE_URL".to_owned()),
        models,
        enums,
    };
    relations::resolve_joins(source, &mut schema, &locations)?;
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
