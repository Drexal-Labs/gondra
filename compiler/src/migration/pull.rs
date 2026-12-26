//! Introspect the supported PostgreSQL schema and verify a DDL round trip before returning it.
use super::catalog::{self, Catalog, Result};
use crate::{postgres, schema};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

fn identifier(sql: &str) -> Result<&str> {
    let name = sql
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(sql);
    if !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "PostgreSQL identifier {sql:?} cannot be represented in a Gondra schema"
        )
        .into());
    }
    Ok(name)
}

fn name(sql: &str, ty: bool) -> Result<String> {
    let db = identifier(sql)?;
    let mut text = String::new();
    for (i, part) in db.split('_').filter(|s| !s.is_empty()).enumerate() {
        let mut letters = part.chars();
        let first = letters.next().unwrap();
        text.push(if ty || i > 0 {
            first.to_ascii_uppercase()
        } else {
            first
        });
        text.push_str(letters.as_str());
    }
    if schema::snake_case(&text) != db || (ty && schema::is_scalar(&text)) {
        text = db.to_owned();
    }
    if schema::snake_case(&text) != db {
        return Err(format!("cannot round-trip case-sensitive identifier {sql:?}").into());
    }
    Ok(text)
}

fn list(sql: &str) -> Result<Vec<String>> {
    let inner = sql
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| format!("unsupported PostgreSQL column list {sql}"))?;
    inner.split(',').map(|s| name(s.trim(), false)).collect()
}

fn scalar(sql: &str, catalog: &Catalog) -> Result<String> {
    let kind = match sql {
        "text" => "String",
        "uuid" => "UUID",
        "integer" => "Int",
        "bigint" => "BigInt",
        "boolean" => "Boolean",
        "double precision" => "Float",
        "numeric" => "Decimal",
        "jsonb" => "JSON",
        "timestamp with time zone" => "DateTime",
        other if identifier(other).is_ok_and(|s| catalog.enums.contains_key(s)) => {
            return name(other, true)
        }
        other => return Err(format!("unsupported PostgreSQL column type {other}").into()),
    };
    Ok(kind.to_owned())
}

fn string_value(expr: &str) -> Option<String> {
    let mut chars = expr.strip_prefix('\'')?.chars().peekable();
    let mut value = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\'' {
            value.push(ch);
            continue;
        }
        if chars.next_if_eq(&'\'').is_some() {
            value.push('\'');
            continue;
        }
        let suffix = chars.collect::<String>();
        return (suffix.is_empty() || suffix.starts_with("::")).then_some(value);
    }
    None
}

fn default_value(expr: &str, kind: &str) -> Result<String> {
    match (expr, kind) {
        ("gen_random_uuid()", "UUID")
        | ("(gen_random_uuid())::text" | "gen_random_uuid()::text", "String") => {
            return Ok("uuid()".into())
        }
        ("now()", "DateTime") => return Ok("now()".into()),
        ("true" | "false", "Boolean") => return Ok(expr.into()),
        _ => (),
    }
    let string = string_value(expr);
    if matches!(kind, "String" | "JSON") {
        if let Some(value) = string {
            return Ok(serde_json::to_string(&value)?);
        }
    } else if !schema::is_scalar(kind) {
        if let Some(value) = string {
            return Ok(identifier(&value)?.to_owned());
        }
    } else if matches!(kind, "Decimal" | "Float" | "Int" | "BigInt") {
        let trimmed = expr
            .split_once("::")
            .map_or(expr, |(n, _)| n)
            .trim_matches(['(', ')']);
        let n = string.as_deref().unwrap_or(trimmed);
        if !n.is_empty()
            && n.chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
        {
            return Ok(n.to_owned());
        }
    }
    Err(format!("unsupported {kind} default {expr}").into())
}

struct ForeignKey {
    table: String,
    target: String,
    fields: Vec<String>,
    references: Vec<String>,
}

fn foreign_key(table: &str, body: &str) -> Result<ForeignKey> {
    let (columns, reference) = body
        .split_once(" REFERENCES ")
        .ok_or("unsupported foreign key")?;
    let (target, rest) = reference
        .split_once('(')
        .ok_or("unsupported foreign key reference")?;
    Ok(ForeignKey {
        table: table.to_owned(),
        target: identifier(target.trim())?.to_owned(),
        fields: list(columns)?,
        references: list(&format!("({rest}"))?,
    })
}

fn available(used: &mut BTreeSet<String>, suggestion: &str) -> String {
    let mut result = suggestion.to_owned();
    let mut n = 2;
    while !used.insert(schema::snake_case(&result)) {
        result = format!("{suggestion}{n}");
        n += 1;
    }
    result
}

fn schema_text(env: &str, catalog: &Catalog) -> Result<String> {
    let mut out = format!(
        "datasource db {{\n  provider = \"postgresql\"\n  url = env({})\n}}\n",
        serde_json::to_string(env)?
    );
    for (ty, labels) in &catalog.enums {
        let labels = labels
            .iter()
            .map(|s| identifier(s))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        writeln!(out, "\nenum {} {{ {labels} }}", name(ty, true)?)?;
    }
    let mut bodies = BTreeMap::new();
    let mut occupied = BTreeMap::new();
    let mut relations = Vec::new();
    for (table_name, table) in &catalog.tables {
        let mut attributes = BTreeMap::<String, String>::new();
        let mut indexes = Vec::new();
        for def in table.constraints.values() {
            if let Some(cols) = def.strip_prefix("PRIMARY KEY ") {
                let columns = list(cols)?;
                if columns.len() != 1 {
                    return Err(
                        format!("composite primary key on {table_name} is unsupported").into(),
                    );
                }
                attributes
                    .entry(columns[0].clone())
                    .or_default()
                    .push_str(" @id");
            } else if let Some(cols) = def.strip_prefix("UNIQUE ") {
                let columns = list(cols)?;
                if columns.len() == 1 {
                    attributes
                        .entry(columns[0].clone())
                        .or_default()
                        .push_str(" @unique");
                } else {
                    indexes.push(format!("@@unique([{}])", columns.join(", ")));
                }
            } else if let Some(body) = def.strip_prefix("FOREIGN KEY ") {
                relations.push(foreign_key(table_name, body)?);
            } else {
                return Err(format!("unsupported constraint on {table_name}: {def}").into());
            }
        }
        for ix in table.indexes.values() {
            let cols = ix
                .definition
                .strip_prefix("btree ")
                .ok_or_else(|| format!("unsupported PostgreSQL index {}", ix.definition))?;
            let columns = list(cols)?;
            indexes.push(format!(
                "@@{}([{}])",
                if ix.unique { "unique" } else { "index" },
                columns.join(", ")
            ));
        }
        let mut text = String::new();
        for (column, details) in &table.columns {
            let field = name(column, false)?;
            let (ty, array) = details
                .ty
                .strip_suffix("[]")
                .map_or((details.ty.as_str(), false), |s| (s, true));
            if array && !details.required {
                return Err(format!("nullable array {table_name}.{column} is unsupported").into());
            }
            let kind = scalar(ty, catalog)?;
            write!(
                text,
                "  {field} {kind}{}{}",
                if array {
                    "[]"
                } else if !details.required {
                    "?"
                } else {
                    ""
                },
                attributes.remove(&field).unwrap_or_default()
            )?;
            if let Some(default) = details.default.as_deref() {
                write!(text, " @default({})", default_value(default, &kind)?)?;
            }
            text.push('\n');
        }
        for ix in indexes {
            writeln!(text, "  {ix}")?;
        }
        occupied.insert(
            table_name.clone(),
            table.columns.keys().cloned().collect::<BTreeSet<_>>(),
        );
        bodies.insert(table_name.clone(), text);
    }
    for fk in &relations {
        let target = name(&fk.target, true)?;
        let table = &catalog.tables[&fk.table];
        let nullable = !table.columns[&schema::snake_case(&fk.fields[0])].required;
        let suggestion = if fk.fields.len() == 1 {
            fk.fields[0].strip_suffix("Id").map(str::to_owned)
        } else {
            None
        }
        .unwrap_or(name(&fk.target, false)?);
        let member = available(occupied.get_mut(&fk.table).unwrap(), &suggestion);
        writeln!(
            bodies.get_mut(&fk.table).unwrap(),
            "  {member} {target}{} @relation(fields: [{}], references: [{}])",
            if nullable { "?" } else { "" },
            fk.fields.join(", "),
            fk.references.join(", ")
        )?;
        if relations
            .iter()
            .filter(|other| other.table == fk.table && other.target == fk.target)
            .count()
            == 1
        {
            let occupied = occupied
                .get_mut(&fk.target)
                .ok_or("cross-namespace relations are unsupported")?;
            let inverse = available(occupied, &format!("{}s", name(&fk.table, false)?));
            writeln!(
                bodies.get_mut(&fk.target).unwrap(),
                "  {inverse} {}[]",
                name(&fk.table, true)?
            )?;
        }
    }
    for (table, body) in bodies {
        writeln!(out, "\nmodel {} {{\n{body}}}", name(&table, true)?)?;
    }
    Ok(out)
}

// Ignore SQL object names, preserving multiplicities and every definition. A PostgreSQL
// UNIQUE constraint and a non-partial unique B-tree index enforce the same lookup key.
fn comparable(mut catalog: Catalog) -> Catalog {
    for table in catalog.tables.values_mut() {
        let mut constraints = Vec::new();
        let mut indexes = Vec::new();
        for (_, d) in std::mem::take(&mut table.constraints) {
            if let Some(cols) = d.strip_prefix("UNIQUE ") {
                indexes.push((true, format!("btree {cols}")));
            } else {
                constraints.push(d);
            }
        }
        indexes.extend(
            std::mem::take(&mut table.indexes)
                .into_values()
                .map(|i| (i.unique, i.definition)),
        );
        constraints.sort();
        indexes.sort();
        table.constraints = constraints
            .into_iter()
            .enumerate()
            .map(|(i, s)| (i.to_string(), s))
            .collect();
        table.indexes = indexes
            .into_iter()
            .enumerate()
            .map(|(i, (unique, definition))| (i.to_string(), catalog::Index { unique, definition }))
            .collect();
    }
    catalog
}

pub(super) fn render(env: &str) -> Result<String> {
    let mut client = super::connection(env)?;
    let mut tx = super::begin(&mut client)?;
    tx.batch_execute("SET LOCAL standard_conforming_strings = on")?;
    let live = catalog::read(&mut tx)?;
    let source = schema_text(env, &live)?;
    let ir = schema::parse(&source)?;
    let canonical = catalog::desired(&mut tx, &postgres::ddl(&ir)?)?;
    if comparable(live) != comparable(canonical) {
        return Err("introspection could not faithfully represent the PostgreSQL catalog".into());
    }
    tx.rollback()?;
    Ok(source)
}
