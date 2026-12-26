//! PostgreSQL catalog state used for migration previews, history and drift checks.
use crate::postgres::ident;
use ::postgres::Transaction;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const HISTORY: &str = "_gondra_migrations";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Catalog {
    pub enums: BTreeMap<String, Vec<String>>,
    pub tables: BTreeMap<String, Table>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Table {
    pub columns: BTreeMap<String, Column>,
    pub constraints: BTreeMap<String, String>,
    pub indexes: BTreeMap<String, Index>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Column {
    pub ty: String,
    pub required: bool,
    pub default: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Index {
    pub unique: bool,
    pub definition: String,
}

pub fn namespace(tx: &mut Transaction) -> Result<String> {
    let value: Option<String> = tx.query_one("SELECT current_schema()::text", &[])?.get(0);
    value.ok_or_else(|| "the connection has no current schema".into())
}

pub fn set_namespace(tx: &mut Transaction, schema: &str) -> Result<()> {
    tx.batch_execute(&format!(
        "SET LOCAL search_path = {}, pg_catalog",
        ident(schema)
    ))?;
    Ok(())
}

// pg_get_indexdef quotes an index or table name that contains spaces. Look for
// the access method outside quoted identifiers, including doubled SQL quotes.
fn index_definition(definition: &str) -> Option<&str> {
    let mut quoted = false;
    for (offset, ch) in definition.char_indices() {
        if ch == '"' {
            quoted = !quoted;
        } else if !quoted {
            if let Some(tail) = definition[offset..].strip_prefix(" USING ") {
                return Some(tail);
            }
        }
    }
    None
}

pub fn read(tx: &mut Transaction) -> Result<Catalog> {
    let mut catalog = Catalog::default();
    for row in tx.query(
        "SELECT t.typname, e.enumlabel FROM pg_type t JOIN pg_enum e ON e.enumtypid=t.oid
        WHERE t.typnamespace=current_schema()::regnamespace ORDER BY e.enumsortorder",
        &[],
    )? {
        catalog
            .enums
            .entry(row.get(0))
            .or_default()
            .push(row.get(1));
    }
    for row in tx.query("SELECT c.relname, c.relkind::text, c.relispartition, c.relrowsecurity, c.relpersistence::text
        FROM pg_class c WHERE c.relnamespace=current_schema()::regnamespace AND c.relkind IN ('r','p','v','m','f','S') AND c.relname<>$1",
        &[&HISTORY])? {
        let name: String = row.get(0);
        if row.get::<_,String>(1) != "r" || row.get::<_,bool>(2) || row.get::<_,bool>(3) || row.get::<_,String>(4) != "p" {
            return Err(format!("unsupported PostgreSQL object {name} in managed schema").into());
        }
        catalog.tables.insert(name, Table::default());
    }
    for row in tx.query("SELECT c.relname, a.attname, format_type(a.atttypid,a.atttypmod), a.attnotnull,
        pg_get_expr(d.adbin,d.adrelid), a.attidentity::text, a.attgenerated::text, a.attcollation<>t.typcollation
        FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid JOIN pg_type t ON t.oid=a.atttypid
        LEFT JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
        WHERE c.relnamespace=current_schema()::regnamespace AND c.relkind='r' AND c.relname<>$1 AND a.attnum>0 AND NOT a.attisdropped",
        &[&HISTORY])? {
        let table: String = row.get(0);
        let name: String = row.get(1);
        if !row.get::<_,String>(5).is_empty() || !row.get::<_,String>(6).is_empty() || row.get::<_,bool>(7) {
            return Err(format!("unsupported generated, identity, or collated column {table}.{name}").into());
        }
        catalog.tables.get_mut(&table).unwrap().columns.insert(name, Column { ty:row.get(2), required:row.get(3), default:row.get(4) });
    }
    for row in tx.query(
        "SELECT r.relname,c.conname,pg_get_constraintdef(c.oid)
        FROM pg_constraint c JOIN pg_class r ON r.oid=c.conrelid
        WHERE r.relnamespace=current_schema()::regnamespace AND r.relname<>$1 AND c.contype<>'n'",
        &[&HISTORY],
    )? {
        let table: String = row.get(0);
        if let Some(t) = catalog.tables.get_mut(&table) {
            t.constraints.insert(row.get(1), row.get(2));
        }
    }
    for row in tx.query("SELECT t.relname,i.relname,x.indisunique, pg_get_indexdef(i.oid)
        FROM pg_index x JOIN pg_class i ON i.oid=x.indexrelid JOIN pg_class t ON t.oid=x.indrelid
        WHERE t.relnamespace=current_schema()::regnamespace AND t.relname<>$1
        AND NOT EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conindid=i.oid AND c.conrelid=t.oid AND c.contype IN ('u','p','x'))",
        &[&HISTORY])? {
        let def: String = row.get(3);
        let tail = index_definition(&def).ok_or("unsupported PostgreSQL index definition")?;
        let table: String = row.get(0);
        if let Some(t) = catalog.tables.get_mut(&table) {
            t.indexes.insert(row.get(1), Index {unique:row.get(2),definition:tail.into()});
        }
    }
    if let Some(row) = tx.query_opt("SELECT tgname FROM pg_trigger g JOIN pg_class r ON r.oid=g.tgrelid WHERE r.relnamespace=current_schema()::regnamespace AND NOT tgisinternal LIMIT 1", &[])? {
        return Err(format!("unsupported user trigger {}", row.get::<_,String>(0)).into());
    }
    Ok(catalog)
}

/// PostgreSQL normalizes defaults, data types and constraints for us. The scratch
/// namespace is created inside the transaction and contains only the generated DDL.
pub fn desired(tx: &mut Transaction, ddl: &str) -> Result<Catalog> {
    let original = namespace(tx)?;
    let pid: i32 = tx.query_one("SELECT pg_backend_pid()", &[])?.get(0);
    let scratch = format!("_gondra_preview_{pid}");
    tx.batch_execute(&format!("CREATE SCHEMA {}", ident(&scratch)))?;
    set_namespace(tx, &scratch)?;
    tx.batch_execute(ddl)?;
    let result = read(tx)?;
    set_namespace(tx, &original)?;
    tx.batch_execute(&format!("DROP SCHEMA {} CASCADE", ident(&scratch)))?;
    Ok(result)
}
