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
    if ty && schema::is_scalar(&text) {
        text.push_str("Model");
    }
    Ok(text)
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

struct Key {
    on_delete: String,
    on_update: String,
    table: String,
    name: String,
    kind: String,
    columns: Vec<String>,
    target: Option<String>,
    references: Vec<String>,
}
struct Ix {
    table: String,
    unique: bool,
    columns: Vec<String>,
    predicate: Option<String>,
}

fn keys(tx: &mut ::postgres::Transaction) -> Result<Vec<Key>> {
    let rows=tx.query("SELECT t.relname,c.conname,c.contype::text,
        ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY k(num,ord) JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.num ORDER BY ord),
        reft.relname, ARRAY(SELECT a.attname::text FROM unnest(c.confkey) WITH ORDINALITY k(num,ord) JOIN pg_attribute a ON a.attrelid=reft.oid AND a.attnum=k.num ORDER BY ord),
        reft.relnamespace=current_schema()::regnamespace,c.confdeltype::text,c.confupdtype::text
        FROM pg_constraint c JOIN pg_class t ON t.oid=c.conrelid LEFT JOIN pg_class reft ON reft.oid=c.confrelid
        WHERE t.relnamespace=current_schema()::regnamespace AND c.contype<>'n' AND t.relname<>'_gondra_migrations' ORDER BY t.relname,c.conname",&[])?;
    rows.iter()
        .map(|r| {
            if r.get::<_, Option<bool>>(6) == Some(false) {
                return Err("cross-namespace relations are unsupported".into());
            }
            Ok(Key {
                table: r.get(0),
                name: r.get(1),
                kind: r.get(2),
                columns: r.get(3),
                target: r.get(4),
                references: r.get(5),
                on_delete: r.get(7),
                on_update: r.get(8),
            })
        })
        .collect()
}

fn indexes(tx: &mut ::postgres::Transaction) -> Result<Vec<Ix>> {
    let rows=tx.query("SELECT t.relname,x.indisunique,
        ARRAY(SELECT a.attname::text FROM unnest(x.indkey) WITH ORDINALITY k(num,ord) JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.num ORDER BY ord),
        pg_get_expr(x.indpred,x.indrelid),x.indnatts,x.indnkeyatts,am.amname
        FROM pg_index x JOIN pg_class t ON t.oid=x.indrelid JOIN pg_class i ON i.oid=x.indexrelid JOIN pg_am am ON am.oid=i.relam
        WHERE t.relnamespace=current_schema()::regnamespace AND t.relname<>'_gondra_migrations' AND NOT EXISTS(SELECT 1 FROM pg_constraint c WHERE c.conindid=i.oid AND c.conrelid=t.oid AND c.contype IN ('u','p','x')) ORDER BY t.relname,i.relname",&[])?;
    rows.iter()
        .map(|r| {
            let columns: Vec<String> = r.get(2);
            if columns.len() != r.get::<_, i16>(4) as usize
                || columns.len() != r.get::<_, i16>(5) as usize
                || r.get::<_, String>(6) != "btree"
            {
                return Err("expression, covering and non-B-tree indexes are unsupported".into());
            }
            Ok(Ix {
                table: r.get(0),
                unique: r.get(1),
                columns,
                predicate: r.get(3),
            })
        })
        .collect()
}

fn schema_name(physical: &str, ty: bool) -> String {
    let ascii = physical
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();
    let prefix = if !ascii.chars().any(|c| c.is_ascii_alphabetic())
        || !ascii
            .trim_start_matches('_')
            .starts_with(|c: char| c.is_ascii_alphabetic())
    {
        if ty {
            "Model_"
        } else {
            "field_"
        }
    } else {
        ""
    };
    let candidate = format!("{prefix}{}", ascii.trim_matches('_'));
    let mut n = name(&candidate, ty).expect("sanitized identifier");
    n.truncate(48);
    n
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

fn schema_text(env: &str, catalog: &Catalog, keys: &[Key], indexes: &[Ix]) -> Result<String> {
    let mut out = format!(
        "datasource db {{\n  provider = \"postgresql\"\n  url = env({})\n}}\n",
        serde_json::to_string(env)?
    );
    let mut types = BTreeSet::new();
    for (ty, labels) in &catalog.enums {
        let rendered = name(ty, true)?;
        if schema::snake_case(&rendered) != *ty {
            return Err(
                format!("database enum type {ty:?} requires an unsupported enum mapping").into(),
            );
        }
        types.insert(schema::snake_case(&rendered));
        let labels = labels
            .iter()
            .map(|s| identifier(s))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        writeln!(out, "\nenum {rendered} {{ {labels} }}")?;
    }
    let mut models = BTreeMap::new();
    let mut fields = BTreeMap::new();
    let mut occupied = BTreeMap::new();
    for (table, details) in &catalog.tables {
        models.insert(
            table.clone(),
            available(&mut types, &schema_name(table, true)),
        );
        let mut used = BTreeSet::new();
        let mut columns = BTreeMap::new();
        for column in details.columns.keys() {
            columns.insert(
                column.clone(),
                available(&mut used, &schema_name(column, false)),
            );
        }
        fields.insert(table.clone(), columns);
        occupied.insert(table.clone(), used);
    }
    let cols = |table: &str, key: &[String]| -> String {
        key.iter()
            .map(|c| fields[table][c].as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut bodies = BTreeMap::new();
    for (table_name, table) in &catalog.tables {
        let mut text = String::new();
        for (column, details) in &table.columns {
            let f = &fields[table_name][column];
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
                "  {f} {kind}{}",
                if array {
                    "[]"
                } else if details.required {
                    ""
                } else {
                    "?"
                }
            )?;
            for k in keys.iter().filter(|k| {
                k.table == *table_name && k.columns.len() == 1 && k.columns[0] == *column
            }) {
                match k.kind.as_str() {
                    "p" => text.push_str(" @id"),
                    "u" => text.push_str(" @unique"),
                    _ => (),
                }
            }
            if let Some(d) = &details.default {
                write!(text, " @default({})", default_value(d, &kind)?)?;
            }
            if schema::snake_case(f) != *column {
                write!(text, " @map({})", serde_json::to_string(column)?)?;
            }
            text.push('\n');
        }
        for k in keys.iter().filter(|k| k.table == *table_name) {
            match k.kind.as_str() {
                "p" | "u" if k.columns.len() > 1 => writeln!(
                    text,
                    "  @@{}([{}])",
                    if k.kind == "p" { "id" } else { "unique" },
                    cols(table_name, &k.columns)
                )?,
                "p" | "u" | "f" => (),
                _ => {
                    return Err(format!("unsupported constraint {} on {table_name}", k.name).into())
                }
            }
        }
        for ix in indexes.iter().filter(|i| i.table == *table_name) {
            let predicate = match &ix.predicate {
                Some(p) => {
                    let key = table
                        .columns
                        .keys()
                        .find(|k| p == *k || *p == postgres::ident(k))
                        .ok_or_else(|| format!("unsupported partial index predicate {p}"))?;
                    format!(", where: {}", fields[table_name][key])
                }
                None => String::new(),
            };
            writeln!(
                text,
                "  @@{}([{}]{predicate})",
                if ix.unique { "unique" } else { "index" },
                cols(table_name, &ix.columns)
            )?;
        }
        if schema::snake_case(&models[table_name]) != *table_name {
            writeln!(text, "  @@map({})", serde_json::to_string(table_name)?)?;
        }
        bodies.insert(table_name.clone(), text);
    }
    for fk in keys.iter().filter(|k| k.kind == "f") {
        let remote = fk.target.as_ref().ok_or("missing foreign-key target")?;
        let target = models
            .get(remote)
            .ok_or("cross-namespace relations are unsupported")?;
        let nullable = !catalog.tables[&fk.table].columns[&fk.columns[0]].required;
        let local = &fields[&fk.table][&fk.columns[0]];
        let suggestion = local
            .strip_suffix("Id")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| schema_name(remote, false));
        let member = available(occupied.get_mut(&fk.table).unwrap(), &suggestion);
        let duplicates = keys
            .iter()
            .filter(|k| k.kind == "f" && k.table == fk.table && k.target == fk.target)
            .count()
            > 1;
        let label = if duplicates {
            serde_json::to_string(&fk.name)?
        } else {
            String::new()
        };
        let mut actions = String::new();
        for (setting, code) in [
            ("onDelete", fk.on_delete.as_str()),
            ("onUpdate", fk.on_update.as_str()),
        ] {
            let action = match code {
                "a" => continue,
                "r" => "Restrict",
                "c" => "Cascade",
                "n" => "SetNull",
                "d" => "SetDefault",
                _ => return Err("unsupported foreign-key referential action".into()),
            };
            write!(actions, ", {setting}: {action}")?;
        }
        writeln!(
            bodies.get_mut(&fk.table).unwrap(),
            "  {member} {target}{} @relation({}fields: [{}], references: [{}]{actions})",
            if nullable { "?" } else { "" },
            if duplicates {
                format!("{label}, ")
            } else {
                String::new()
            },
            cols(&fk.table, &fk.columns),
            cols(remote, &fk.references)
        )?;
        let same_columns = |cols: &[String]| {
            cols.len() == fk.columns.len() && fk.columns.iter().all(|c| cols.contains(c))
        };
        let unique = keys.iter().any(|k| {
            k.table == fk.table && matches!(k.kind.as_str(), "p" | "u") && same_columns(&k.columns)
        }) || indexes.iter().any(|i| {
            i.table == fk.table && i.unique && i.predicate.is_none() && same_columns(&i.columns)
        });
        let suggestion = format!(
            "{}{}",
            schema_name(&fk.table, false),
            if unique { "" } else { "s" }
        );
        let inverse = available(occupied.get_mut(remote).unwrap(), &suggestion);
        writeln!(
            bodies.get_mut(remote).unwrap(),
            "  {inverse} {}{}{}",
            models[&fk.table],
            if unique { "?" } else { "[]" },
            if duplicates {
                format!(" @relation({label})")
            } else {
                String::new()
            }
        )?;
    }
    for (table, body) in bodies {
        writeln!(out, "\nmodel {} {{\n{body}}}", models[&table])?;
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
    let source = schema_text(env, &live, &keys(&mut tx)?, &indexes(&mut tx)?)?;
    let ir = schema::parse(&source)?;
    let canonical = catalog::desired(&mut tx, &postgres::ddl(&ir)?)?;
    if comparable(live) != comparable(canonical) {
        return Err("introspection could not faithfully represent the PostgreSQL catalog".into());
    }
    tx.rollback()?;
    Ok(source)
}
