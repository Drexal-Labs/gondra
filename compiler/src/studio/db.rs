//! Studio queries use catalog-validated identifiers and bind all user input.
use super::{ApiError, ApiResult, Input};
use gondra::postgres::ident;
use postgres::{types::ToSql, Client, Transaction};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Serialize)]
struct Column {
    name: String,
    kind: String,
    nullable: bool,
    writable: bool,
    primary: bool,
}
#[derive(Serialize)]
struct Table {
    name: String,
    columns: Vec<Column>,
}
#[derive(Serialize)]
struct Link {
    table: String,
    fields: Vec<String>,
    target: String,
    references: Vec<String>,
}

fn tables(tx: &mut Transaction) -> ApiResult<Vec<Table>> {
    let rows=tx.query("SELECT r.relname, a.attname, format_type(a.atttypid,a.atttypmod), NOT a.attnotnull,
        a.attgenerated='' AND a.attidentity='', EXISTS(SELECT 1 FROM pg_index i WHERE i.indrelid=r.oid AND i.indisprimary AND a.attnum=ANY(i.indkey))
        FROM pg_class r JOIN pg_attribute a ON a.attrelid=r.oid AND a.attnum>0 AND NOT a.attisdropped
        WHERE r.relnamespace=current_schema()::regnamespace AND r.relkind IN ('r','p') AND r.relname<>'_gondra_migrations'
        AND has_table_privilege(r.oid,'SELECT') ORDER BY r.relname,a.attnum",&[])?;
    let mut tables = BTreeMap::<String, Vec<Column>>::new();
    for row in rows {
        tables.entry(row.get(0)).or_default().push(Column {
            name: row.get(1),
            kind: row.get(2),
            nullable: row.get(3),
            writable: row.get(4),
            primary: row.get(5),
        });
    }
    Ok(tables
        .into_iter()
        .map(|(name, columns)| Table { name, columns })
        .collect())
}
pub(super) fn catalog(tx: &mut Transaction, writable: bool) -> ApiResult<Value> {
    let db = tx.query_one("SELECT current_database(), current_schema()::text", &[])?;
    let tables = tables(tx)?;
    let links=tx.query("SELECT l.relname, ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY AS k(n,o) JOIN pg_attribute a ON a.attrelid=l.oid AND a.attnum=k.n ORDER BY k.o),
        r.relname,ARRAY(SELECT a.attname::text FROM unnest(c.confkey) WITH ORDINALITY AS k(n,o) JOIN pg_attribute a ON a.attrelid=r.oid AND a.attnum=k.n ORDER BY k.o)
        FROM pg_constraint c JOIN pg_class l ON l.oid=c.conrelid JOIN pg_class r ON r.oid=c.confrelid
        WHERE c.contype='f' AND l.relnamespace=current_schema()::regnamespace AND r.relnamespace=l.relnamespace
        AND has_table_privilege(l.oid,'SELECT') AND has_table_privilege(r.oid,'SELECT') ORDER BY l.relname,c.conname",&[])?
        .into_iter().map(|r|Link{table:r.get(0),fields:r.get(1),target:r.get(2),references:r.get(3)}).collect::<Vec<_>>();
    let indexes=tx.query("SELECT tablename, indexname, indexdef FROM pg_indexes WHERE schemaname=current_schema() ORDER BY tablename,indexname",&[])?
        .into_iter().map(|r|json!({"table":r.get::<_,String>(0),"name":r.get::<_,String>(1),"definition":r.get::<_,String>(2)})).collect::<Vec<_>>();
    let constraints=tx.query("SELECT r.relname,c.conname,pg_get_constraintdef(c.oid) FROM pg_constraint c JOIN pg_class r ON r.oid=c.conrelid
        WHERE r.relnamespace=current_schema()::regnamespace ORDER BY r.relname,c.conname",&[])?
        .into_iter().map(|r|json!({"table":r.get::<_,String>(0),"name":r.get::<_,String>(1),"definition":r.get::<_,String>(2)})).collect::<Vec<_>>();
    Ok(
        json!({"database":db.get::<_,String>(0),"namespace":db.get::<_,Option<String>>(1),"tables":tables,"links":links,"indexes":indexes,"constraints":constraints,"writable":writable}),
    )
}

impl Table {
    fn column(&self, name: &str) -> ApiResult<&Column> {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| ApiError::invalid("Unknown column"))
    }
    fn primary(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter().filter(|c| c.primary)
    }
}
fn read_rows(tx: &mut Transaction, name: &str, table: &Table, args: &Input) -> ApiResult<Value> {
    let mut binds = Vec::<String>::new();
    let mut clauses = Vec::new();
    if let Some(s) = args.search.as_ref().filter(|s| !s.is_empty()) {
        binds.push(s.clone());
        clauses.push("strpos(lower(to_jsonb(t)::text),lower($1))>0".into());
    }
    if let Some(col) = args.filter.as_deref() {
        let field = ident(&table.column(col)?.name);
        if let Some(value) = &args.value {
            binds.push(value.clone());
            clauses.push(format!("t.{field}::text=${}", binds.len()));
        } else {
            clauses.push(format!("t.{field} IS NULL"));
        }
    }
    let mut order = Vec::new();
    if let Some(sort) = &args.sort {
        let field = table.column(sort)?;
        order.push(format!(
            "t.{} {}",
            ident(&field.name),
            if args.desc { "DESC" } else { "ASC" }
        ));
    }
    for col in table.primary() {
        if args.sort.as_ref() != Some(&col.name) {
            order.push(format!("t.{}", ident(&col.name)));
        }
    }
    if order.is_empty() {
        order.push("t.tableoid, t.ctid".into());
    }
    // Values travel as PostgreSQL text, preserving bigint, numeric and temporal precision in JS.
    let fields = table
        .columns
        .iter()
        .map(|c| format!("t.{}::text", ident(&c.name)))
        .collect::<Vec<_>>()
        .join(",");
    let filter = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let limit = i64::from(args.limit.unwrap_or(40).clamp(1, 100));
    let offset = i64::from(args.offset.unwrap_or(0));
    let fetch = limit + 1;
    let mut params: Vec<&(dyn ToSql + Sync)> = binds.iter().map(|v| v as _).collect();
    let sql=format!("SELECT t.xmin::text,ARRAY[{fields}]::text[] FROM {name} t{filter} ORDER BY {} LIMIT ${} OFFSET ${}",order.join(","),params.len()+1,params.len()+2);
    params.push(&fetch);
    params.push(&offset);
    let result = tx.query(&sql, &params)?;
    let more = result.len() > limit as usize;
    let rows = result
        .into_iter()
        .take(limit as usize)
        .map(|r| {
            let values: Vec<Option<String>> = r.get(1);
            let cells = table
                .columns
                .iter()
                .map(|c| &c.name)
                .zip(values)
                .collect::<BTreeMap<_, _>>();
            json!({"version":r.get::<_,String>(0),"values":cells})
        })
        .collect::<Vec<_>>();
    Ok(json!({"rows":rows,"more":more,"offset":offset}))
}

fn mutate(tx: &mut Transaction, name: &str, table: &Table, request: &Input) -> ApiResult<Value> {
    let pk = table.primary().collect::<Vec<_>>();
    if pk.is_empty() || request.key.len() != pk.len() {
        return Err(ApiError::invalid("A complete primary key is required"));
    }
    let version = request
        .version
        .as_ref()
        .ok_or_else(|| ApiError::invalid("A row version is required"))?;
    let mut params = Vec::<Option<String>>::new();
    let mut predicates = Vec::new();
    for col in pk {
        let value = request
            .key
            .get(&col.name)
            .ok_or_else(|| ApiError::invalid("Missing primary key field"))?;
        params.push(Some(value.clone()));
        predicates.push(format!(
            "{}=(${}::text)::{}",
            ident(&col.name),
            params.len(),
            col.kind
        ));
    }
    params.push(Some(version.clone()));
    predicates.push(format!("xmin::text=${}", params.len()));
    let action = if request.op == "delete" {
        if request.confirm.as_deref() != Some(table.name.as_str()) {
            return Err(ApiError::invalid("Confirm deletion with the table name"));
        }
        format!("DELETE FROM {name}")
    } else {
        if request.changes.is_empty() {
            return Err(ApiError::invalid("Choose at least one field to update"));
        }
        let mut sets = Vec::new();
        for (col, value) in &request.changes {
            let field = table.column(col)?;
            if field.primary || !field.writable {
                return Err(ApiError::invalid(
                    "Primary, identity and generated fields are read-only",
                ));
            }
            params.push(value.clone());
            sets.push(format!(
                "{}=(${}::text)::{}",
                ident(col),
                params.len(),
                field.kind
            ));
        }
        format!("UPDATE {name} SET {}", sets.join(","))
    };
    let binds = params
        .iter()
        .map(|p| p as &(dyn ToSql + Sync))
        .collect::<Vec<_>>();
    let changed = tx.execute(
        &format!("{action} WHERE {}", predicates.join(" AND ")),
        &binds,
    )?;
    if changed != 1 {
        return Err(ApiError(
            409,
            "The record changed or was removed. Refresh and try again.".into(),
        ));
    }
    Ok(json!({"affected":changed}))
}
pub fn dispatch(client: &mut Client, req: &Input, writable: bool) -> ApiResult<Value> {
    let mutation = matches!(req.op.as_str(), "update" | "delete");
    if mutation && !writable {
        return Err(ApiError(
            403,
            "This Studio session is read-only. Start Studio with --write to edit.".into(),
        ));
    }
    let mut tx = client.build_transaction().read_only(!mutation).start()?;
    tx.batch_execute("SET LOCAL statement_timeout='8s'; SET LOCAL lock_timeout='2s'")?;
    let result = match req.op.as_str() {
        "catalog" => catalog(&mut tx, writable)?,
        "activity" => {
            let rows=tx.query("SELECT pid,state,wait_event_type,CASE WHEN state='active' THEN extract(epoch from (clock_timestamp()-query_start))::float8 END,
                CASE WHEN state='active' AND upper(split_part(ltrim(query),' ',1)) IN ('SELECT','INSERT','UPDATE','DELETE','COMMIT','BEGIN','ALTER','CREATE','DROP','WITH') THEN upper(split_part(ltrim(query),' ',1)) END
                FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND backend_type='client backend' ORDER BY query_start DESC NULLS LAST LIMIT 100",&[])?;
            json!(rows.into_iter().map(|r|json!({"pid":r.get::<_,i32>(0),"state":r.get::<_,Option<String>>(1),"wait":r.get::<_,Option<String>>(2),"seconds":r.get::<_,Option<f64>>(3),"operation":r.get::<_,Option<String>>(4)})).collect::<Vec<_>>())
        }
        "migrations" => {
            let exists:bool=tx.query_one("SELECT to_regclass(format('%I._gondra_migrations',current_schema())) IS NOT NULL",&[])?.get(0);
            if !exists {
                json!([])
            } else {
                let ns: String = tx.query_one("SELECT current_schema()::text", &[])?.get(0);
                let sql=format!("SELECT name,applied_at::text,checksum FROM {}._gondra_migrations ORDER BY name DESC",ident(&ns));
                json!(tx.query(&sql,&[])?.into_iter().map(|r|json!({"name":r.get::<_,String>(0),"applied":r.get::<_,String>(1),"checksum":r.get::<_,String>(2)})).collect::<Vec<_>>())
            }
        }
        "rows" | "update" | "delete" => {
            let table = tables(&mut tx)?
                .into_iter()
                .find(|t| Some(&t.name) == req.table.as_ref())
                .ok_or_else(|| ApiError::invalid("Unknown table"))?;
            let ns: String = tx.query_one("SELECT current_schema()::text", &[])?.get(0);
            let name = format!("{}.{}", ident(&ns), ident(&table.name));
            if mutation {
                mutate(&mut tx, &name, &table, req)?
            } else {
                read_rows(&mut tx, &name, &table, req)?
            }
        }
        _ => return Err(ApiError::invalid("Unknown Studio operation")),
    };
    tx.commit()?;
    Ok(result)
}
