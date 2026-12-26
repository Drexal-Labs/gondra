use crate::schema::{is_scalar, snake_case, Enum, Field, Index, Model, Relation, Schema};
use sha2::{Digest, Sha256};

pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn table(model: &Model) -> String {
    ident(&snake_case(&model.name))
}

pub fn column(field: &Field) -> String {
    ident(&snake_case(&field.name))
}

pub fn sql_type(field: &Field) -> Result<String, String> {
    let base = match field.kind.as_str() {
        "String" => "text",
        "UUID" => "uuid",
        "Int" => "integer",
        "BigInt" => "bigint",
        "Boolean" => "boolean",
        "Float" => "double precision",
        "DateTime" => "timestamp with time zone",
        "Decimal" => "numeric",
        "JSON" => "jsonb",
        kind => {
            let name = ident(&snake_case(kind));
            return Ok(if field.list {
                format!("{name}[]")
            } else {
                name
            });
        }
    };
    Ok(if field.list {
        format!("{base}[]")
    } else {
        base.to_owned()
    })
}

pub fn default_sql(field: &Field) -> Result<Option<String>, String> {
    let Some(value) = field.default.as_deref() else {
        return Ok(None);
    };
    let result = match value {
        label if !is_scalar(&field.kind) => string_literal(label),
        "uuid()" if field.kind == "String" => "gen_random_uuid()::text".to_owned(),
        "uuid()" => "gen_random_uuid()".to_owned(),
        "now()" => "now()".to_owned(),
        literal if literal.starts_with('"') => {
            let decoded: String = serde_json::from_str(literal).map_err(|e| e.to_string())?;
            string_literal(&decoded)
        }
        literal if matches!(literal, "true" | "false") || literal.parse::<f64>().is_ok() => {
            literal.to_owned()
        }
        other => return Err(format!("unsupported default {other} on {}", field.name)),
    };
    Ok(Some(result))
}

pub fn column_definition(field: &Field) -> Result<String, String> {
    let mut sql = format!("{} {}", column(field), sql_type(field)?);
    if !field.nullable {
        sql.push_str(" NOT NULL");
    }
    if let Some(value) = default_sql(field)? {
        sql.push_str(&format!(" DEFAULT {value}"));
    }
    if field.id {
        sql.push_str(" PRIMARY KEY");
    } else if field.unique {
        sql.push_str(" UNIQUE");
    }
    Ok(sql)
}

pub fn create_table(model: &Model) -> Result<String, String> {
    let fields = model
        .fields
        .iter()
        .map(|field| -> Result<String, String> {
            let definition = column_definition(field)?;
            match key_name(model, field) {
                Some(name) if name.len() == 63 => {
                    let keyword = if field.id { "PRIMARY KEY" } else { "UNIQUE" };
                    let prefix = definition
                        .strip_suffix(keyword)
                        .expect("key is last in column definition");
                    Ok(format!("{prefix}CONSTRAINT {} {keyword}", ident(&name)))
                }
                _ => Ok(definition),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!(
        "CREATE TABLE {} (\n    {}\n);",
        table(model),
        fields.join(",\n    ")
    ))
}

fn string_literal(value: &str) -> String {
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

fn derived_name(parts: &[String], purpose: &str) -> String {
    let name = format!(
        "{}_{purpose}",
        parts
            .iter()
            .map(|p| snake_case(p))
            .collect::<Vec<_>>()
            .join("_")
    );
    if name.len() <= 63 {
        return name;
    }
    let hash = format!("{:x}", Sha256::digest(name.as_bytes()));
    format!("{}_{}", &name[..46], &hash[..16])
}

pub fn key_name(model: &Model, field: &Field) -> Option<String> {
    if field.id {
        Some(derived_name(std::slice::from_ref(&model.name), "pkey"))
    } else if field.unique {
        Some(derived_name(
            &[model.name.clone(), field.name.clone()],
            "key",
        ))
    } else {
        None
    }
}

pub fn index_name(model: &Model, index: &Index) -> String {
    let mut parts = vec![model.name.clone()];
    parts.extend(index.fields.iter().cloned());
    derived_name(&parts, if index.unique { "key" } else { "idx" })
}

pub fn foreign_key_name(model: &Model, relation: &Relation) -> String {
    derived_name(&[model.name.clone(), relation.name.clone()], "fkey")
}

pub fn create_enum(enumeration: &Enum) -> String {
    let labels = enumeration
        .values
        .iter()
        .map(|s| string_literal(s))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "CREATE TYPE {} AS ENUM ({labels});",
        ident(&snake_case(&enumeration.name))
    )
}

fn column_list(names: &[String]) -> String {
    names
        .iter()
        .map(|s| ident(&snake_case(s)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn create_index(model: &Model, index: &Index) -> String {
    format!(
        "CREATE {}INDEX {} ON {} ({});",
        if index.unique { "UNIQUE " } else { "" },
        ident(&index_name(model, index)),
        table(model),
        column_list(&index.fields)
    )
}

pub fn add_foreign_key(model: &Model, relation: &Relation) -> String {
    format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({});",
        table(model),
        ident(&foreign_key_name(model, relation)),
        column_list(&relation.fields),
        ident(&snake_case(&relation.target)),
        column_list(&relation.references)
    )
}

pub fn ddl(schema: &Schema) -> Result<String, String> {
    let mut statements = schema.enums.iter().map(create_enum).collect::<Vec<_>>();
    for model in &schema.models {
        statements.push(create_table(model)?);
    }
    for model in &schema.models {
        for index in &model.indexes {
            statements.push(create_index(model, index));
        }
    }
    // Defer foreign keys until every referenced table and unique index exists, including cycles.
    for model in &schema.models {
        for relation in model.relations.iter().filter(|r| !r.list) {
            statements.push(add_foreign_key(model, relation));
        }
    }
    Ok(format!(
        "-- Generated by Gondra. Apply to an empty PostgreSQL schema.\n{}\n",
        statements.join("\n\n")
    ))
}
