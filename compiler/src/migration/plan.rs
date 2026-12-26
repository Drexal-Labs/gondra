use super::catalog::{Catalog, Column, Result};
use crate::postgres::ident;

#[derive(Default)]
pub struct Plan {
    steps: Vec<String>,
    pub destructive: Vec<String>,
}

impl Plan {
    pub fn sql(&self) -> String {
        self.steps.iter().map(|s| format!("{s};\n")).collect()
    }
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
    pub fn require_consent(&self, allow: bool) -> Result<()> {
        if !allow && !self.destructive.is_empty() {
            return Err(format!(
                "{}; preview the SQL and pass --allow-destructive to apply",
                self.destructive.join(", ")
            )
            .into());
        }
        Ok(())
    }
}

fn definition(name: &str, col: &Column) -> String {
    let mut result = format!("{} {}", ident(name), col.ty);
    if col.required {
        result.push_str(" NOT NULL");
    }
    if let Some(default) = &col.default {
        result.push_str(&format!(" DEFAULT {default}"));
    }
    result
}

fn literal(value: &str) -> String {
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

// PostgreSQL may require even an unchanged foreign key to be released while
// changing its column type or the unique index that enforces its target key.
fn key_definition_changed(old: &Catalog, new: &Catalog) -> bool {
    old.tables.iter().any(|(name, table)| {
        let Some(target) = new.tables.get(name) else {
            return false;
        };
        table
            .columns
            .iter()
            .any(|(n, c)| target.columns.get(n).is_some_and(|next| next.ty != c.ty))
            || table.constraints.iter().any(|(n, def)| {
                (def.starts_with("PRIMARY KEY") || def.starts_with("UNIQUE"))
                    && target.constraints.get(n) != Some(def)
            })
            || table
                .indexes
                .iter()
                .any(|(n, idx)| idx.unique && target.indexes.get(n) != Some(idx))
    })
}

pub fn diff(old: &Catalog, new: &Catalog) -> Result<Plan> {
    let mut plan = Plan::default();
    if old == new {
        return Ok(plan);
    }
    for (name, values) in &new.enums {
        let ty = ident(name);
        match old.enums.get(name) {
            None => plan.steps.push(format!("CREATE TYPE {ty} AS ENUM ({})", values.iter().map(|v| literal(v)).collect::<Vec<_>>().join(", "))),
            Some(previous) if values.starts_with(previous) => {
                for value in &values[previous.len()..] { plan.steps.push(format!("ALTER TYPE {ty} ADD VALUE {}", literal(value))); }
            }
            Some(_) => return Err(format!("changing the order or removing labels of enum {name} requires an explicit data migration").into()),
        }
    }
    // Release dependent foreign keys before changing referenced keys or column types.
    let rebuild_foreign = key_definition_changed(old, new);
    let mut remove_local = Vec::new();
    let mut add_local = Vec::new();
    let mut add_foreign = Vec::new();
    for (name, table) in &old.tables {
        let target = new.tables.get(name);
        for (key, sql) in &table.constraints {
            let foreign = sql.starts_with("FOREIGN KEY");
            if (foreign && rebuild_foreign)
                || target.and_then(|t| t.constraints.get(key)) != Some(sql)
            {
                let step = format!("ALTER TABLE {} DROP CONSTRAINT {}", ident(name), ident(key));
                if foreign {
                    plan.steps.push(step);
                } else {
                    remove_local.push(step);
                }
            }
        }
        for (idx, spec) in &table.indexes {
            if target.and_then(|t| t.indexes.get(idx)) != Some(spec) {
                remove_local.push(format!("DROP INDEX {}", ident(idx)));
            }
        }
    }
    plan.steps.extend(remove_local);
    for name in old
        .tables
        .keys()
        .filter(|name| !new.tables.contains_key(*name))
    {
        plan.destructive.push(format!("drops table {name}"));
        plan.steps.push(format!("DROP TABLE {}", ident(name)));
    }
    for (name, table) in &new.tables {
        let rel = ident(name);
        if let Some(before) = old.tables.get(name) {
            for col in before
                .columns
                .keys()
                .filter(|c| !table.columns.contains_key(*c))
            {
                plan.destructive.push(format!("drops column {name}.{col}"));
                plan.steps
                    .push(format!("ALTER TABLE {rel} DROP COLUMN {}", ident(col)));
            }
            for (col, next) in &table.columns {
                let column = ident(col);
                let Some(prev) = before.columns.get(col) else {
                    plan.steps.push(format!(
                        "ALTER TABLE {rel} ADD COLUMN {}",
                        definition(col, next)
                    ));
                    continue;
                };
                let prefix = format!("ALTER TABLE {rel} ALTER COLUMN {column}");
                let changed_type = prev.ty != next.ty;
                if changed_type {
                    plan.destructive.push(format!(
                        "converts {name}.{col} from {} to {}",
                        prev.ty, next.ty
                    ));
                    if prev.default.is_some() {
                        plan.steps.push(format!("{prefix} DROP DEFAULT"));
                    }
                    plan.steps.push(format!(
                        "{prefix} TYPE {} USING {column}::{}",
                        next.ty, next.ty
                    ));
                }
                if (changed_type && next.default.is_some())
                    || (!changed_type && next.default != prev.default)
                {
                    let change = next
                        .default
                        .as_ref()
                        .map(|d| format!("SET DEFAULT {d}"))
                        .unwrap_or("DROP DEFAULT".into());
                    plan.steps.push(format!("{prefix} {change}"));
                }
                if prev.required != next.required {
                    plan.steps.push(format!(
                        "{prefix} {} NOT NULL",
                        if next.required { "SET" } else { "DROP" }
                    ));
                }
            }
        } else {
            let columns = table
                .columns
                .iter()
                .map(|(name, c)| definition(name, c))
                .collect::<Vec<_>>();
            plan.steps.push(format!(
                "CREATE TABLE {rel} (\n    {}\n)",
                columns.join(",\n    ")
            ));
        }
        let previous = old.tables.get(name);
        for (key, sql) in &table.constraints {
            let step = format!("ALTER TABLE {rel} ADD CONSTRAINT {} {sql}", ident(key));
            if sql.starts_with("FOREIGN KEY") {
                if rebuild_foreign || previous.and_then(|t| t.constraints.get(key)) != Some(sql) {
                    add_foreign.push(step);
                }
            } else if previous.and_then(|t| t.constraints.get(key)) != Some(sql) {
                add_local.push(step);
            }
        }
        for (idx, spec) in &table.indexes {
            if previous.and_then(|t| t.indexes.get(idx)) != Some(spec) {
                let unique = if spec.unique { "UNIQUE " } else { "" };
                add_local.push(format!(
                    "CREATE {unique}INDEX {} ON {rel} USING {}",
                    ident(idx),
                    spec.definition
                ));
            }
        }
    }
    plan.steps.extend(add_local);
    plan.steps.extend(add_foreign);
    for name in old.enums.keys().filter(|n| !new.enums.contains_key(*n)) {
        plan.destructive.push(format!("drops enum {name}"));
        plan.steps.push(format!("DROP TYPE {}", ident(name)));
    }
    Ok(plan)
}
