use std::collections::{HashMap, HashSet};

use super::ast::{Argument, AstField, Span, Value};
use super::{diagnostic, Action, Join, Model, Relation, Schema};

pub(super) fn relation(source: &str, field: AstField) -> Result<Relation, String> {
    let mut relation = Relation {
        label: None,
        join: None,
        on_delete: None,
        on_update: None,
        name: field.name.value,
        target: field.kind.value,
        nullable: field.nullable,
        list: field.list,
        fields: vec![],
        references: vec![],
    };
    if field.attributes.is_empty() {
        return Ok(relation);
    }
    if field.attributes.len() != 1 || field.attributes[0].name.value != "relation" {
        return Err(diagnostic(
            source,
            field.name.span,
            "model fields only accept a relation attribute",
        ));
    }
    let attr = field.attributes.into_iter().next().unwrap();
    let arguments = match attr.argument.map(|v| v.value) {
        Some(Value::String(label)) if !label.is_empty() => {
            relation.label = Some(label);
            return Ok(relation);
        }
        Some(Value::Named(label, arguments)) if !field.list => {
            relation.label = label;
            arguments
        }
        _ => {
            return Err(diagnostic(
                source,
                attr.name.span,
                "invalid relation arguments",
            ))
        }
    };
    for (key, values) in arguments {
        let values = match values {
            Argument::Fields(fields) => fields,
            Argument::Action(action) => {
                let slot = match key.value.as_str() {
                    "onDelete" => &mut relation.on_delete,
                    "onUpdate" => &mut relation.on_update,
                    _ => {
                        return Err(diagnostic(
                            source,
                            key.span,
                            "expected onDelete or onUpdate",
                        ))
                    }
                };
                let action = match action.value.as_str() {
                    "Cascade" => Action::Cascade,
                    "Restrict" => Action::Restrict,
                    "NoAction" => Action::NoAction,
                    "SetNull" if relation.nullable => Action::SetNull,
                    "SetDefault" => Action::SetDefault,
                    _ => {
                        return Err(diagnostic(
                            source,
                            action.span,
                            "invalid referential action; SetNull requires an optional relation",
                        ))
                    }
                };
                if slot.replace(action).is_some() {
                    return Err(diagnostic(source, key.span, "duplicate referential action"));
                }
                continue;
            }
        };
        let dest = match key.value.as_str() {
            "fields" => &mut relation.fields,
            "references" => &mut relation.references,
            _ => {
                return Err(diagnostic(
                    source,
                    key.span,
                    "expected fields or references",
                ))
            }
        };
        if !dest.is_empty() {
            return Err(diagnostic(source, key.span, "duplicate relation argument"));
        }
        for value in values {
            if dest.contains(&value.value) {
                return Err(diagnostic(source, value.span, "duplicate relation column"));
            }
            dest.push(value.value);
        }
    }
    if relation.fields.is_empty() || relation.fields.len() != relation.references.len() {
        return Err(diagnostic(
            source,
            attr.name.span,
            "relation fields and references must have the same nonzero length",
        ));
    }
    Ok(relation)
}

fn unique_key(model: &Model, key: &[String]) -> bool {
    let same_columns =
        |columns: &[String]| columns.len() == key.len() && key.iter().all(|c| columns.contains(c));
    (same_columns(&model.primary_key) && !key.is_empty())
        || (key.len() == 1
            && model
                .fields
                .iter()
                .any(|f| f.name == key[0] && (f.id || f.unique)))
        || model
            .indexes
            .iter()
            .any(|i| i.unique && i.predicate.is_none() && same_columns(&i.fields))
}

fn relation_error(model: &Model, target: &Model, relation: &Relation) -> Option<String> {
    if relation.join.is_some() {
        return None;
    }
    if relation.fields.is_empty() {
        let owners = target
            .relations
            .iter()
            .filter(|r| !r.fields.is_empty() && r.target == model.name && r.label == relation.label)
            .collect::<Vec<_>>();
        if owners.len() != 1 {
            return Some(
                "inverse relation needs exactly one matching owning relation on the target".into(),
            );
        }
        if model
            .relations
            .iter()
            .filter(|r| {
                r.fields.is_empty() && r.target == relation.target && r.label == relation.label
            })
            .count()
            != 1
        {
            return Some("multiple inverse fields refer to the same owning relation".into());
        }
        if !relation.list && (!relation.nullable || !unique_key(target, &owners[0].fields)) {
            return Some(
                "inverse singular relation must be optional and use a unique foreign key".into(),
            );
        }
        return None;
    }
    for (local, remote) in relation.fields.iter().zip(&relation.references) {
        let Some(local_field) = model.fields.iter().find(|f| f.name == *local) else {
            return Some(format!("foreign key column `{local}` does not exist"));
        };
        let Some(remote_field) = target.fields.iter().find(|f| f.name == *remote) else {
            return Some(format!("referenced column `{remote}` does not exist"));
        };
        if local_field.kind != remote_field.kind || local_field.list || remote_field.list {
            return Some(format!("foreign key `{local}` and referenced column `{remote}` must have matching scalar types"));
        }
        if local_field.nullable != relation.nullable {
            return Some(format!(
                "relation nullability must match foreign key `{local}`"
            ));
        }
    }
    if !unique_key(target, &relation.references) {
        return Some("referenced columns must form a primary or unique key".into());
    }
    None
}

type Locations = HashMap<(String, String), Span>;

pub(super) fn resolve_joins(
    source: &str,
    schema: &mut Schema,
    locations: &Locations,
) -> Result<(), String> {
    let mut assignments = Vec::new();
    for (mi, m) in schema.models.iter().enumerate() {
        for (ri, r) in m.relations.iter().enumerate().filter(|(_, r)| r.list) {
            let target = schema
                .models
                .iter()
                .find(|t| t.name == r.target)
                .expect("resolved model");
            let opposite = target
                .relations
                .iter()
                .filter(|o| {
                    o.target == m.name
                        && o.label == r.label
                        && !(target.name == m.name && o.name == r.name)
                })
                .collect::<Vec<_>>();
            if opposite.len() == 1 && opposite[0].list {
                if m.primary_fields().len() != 1 || target.primary_fields().len() != 1 {
                    return Err(diagnostic(source,locations[&(m.name.clone(),r.name.clone())].clone(),"implicit many-to-many needs a single-column primary key on both sides; use an explicit junction model for composite keys"));
                }
                let ours = (&m.name, &r.name);
                let theirs = (&target.name, &opposite[0].name);
                let (a, b, local, other) = if ours < theirs {
                    (ours, theirs, "a", "b")
                } else {
                    (theirs, ours, "b", "a")
                };
                let table = crate::postgres::derived_name(
                    &[
                        "gondra".into(),
                        super::snake_case(a.0),
                        super::snake_case(a.1),
                        super::snake_case(b.0),
                        super::snake_case(b.1),
                    ],
                    "link",
                );
                assignments.push((
                    mi,
                    ri,
                    Join {
                        table,
                        local_column: local.into(),
                        target_column: other.into(),
                    },
                ));
            }
        }
    }
    for (model, relation, join) in assignments {
        schema.models[model].relations[relation].join = Some(join);
    }
    Ok(())
}

pub(super) fn validate(
    source: &str,
    schema: &Schema,
    locations: &HashMap<(String, String), Span>,
) -> Result<(), String> {
    let mut namespace = schema
        .enums
        .iter()
        .map(|e| super::snake_case(&e.name))
        .collect::<HashSet<_>>();
    for model in &schema.models {
        if !namespace.insert(model.db_name()) || model.db_name() == "_gondra_migrations" {
            return Err(diagnostic(
                source,
                locations[&(model.name.clone(), String::new())].clone(),
                "duplicate or reserved database table name",
            ));
        }
    }
    for model in &schema.models {
        let model_span = &locations[&(model.name.clone(), String::new())];
        if !model.primary_key.is_empty()
            && !namespace.insert(crate::postgres::derived_name(&[model.db_name()], "pkey"))
        {
            return Err(diagnostic(
                source,
                model_span.clone(),
                "composite primary key name collides with another SQL object",
            ));
        }
        for field in &model.fields {
            if let Some(name) = crate::postgres::key_name(model, field) {
                if !namespace.insert(name.clone()) {
                    return Err(diagnostic(
                        source,
                        model_span.clone(),
                        &format!("duplicate SQL name `{name}`"),
                    ));
                }
            }
        }
        let mut index_columns = HashSet::new();
        for index in &model.indexes {
            if index.predicate.as_ref().is_some_and(|p| {
                !model
                    .fields
                    .iter()
                    .any(|f| f.name == *p && f.kind == "Boolean" && !f.list)
            }) {
                return Err(diagnostic(
                    source,
                    model_span.clone(),
                    "partial index predicate must name a Boolean column",
                ));
            }
            if !index_columns.insert((&index.fields, index.unique, &index.predicate))
                || index.fields.iter().collect::<HashSet<_>>().len() != index.fields.len()
            {
                return Err(diagnostic(
                    source,
                    model_span.clone(),
                    "duplicate index declaration or column",
                ));
            }
            for column in &index.fields {
                if !model.fields.iter().any(|f| f.name == *column) {
                    return Err(diagnostic(
                        source,
                        model_span.clone(),
                        &format!("index refers to unknown column `{column}`"),
                    ));
                }
            }
            let name = crate::postgres::index_name(model, index);
            if !namespace.insert(name.clone()) {
                return Err(diagnostic(
                    source,
                    model_span.clone(),
                    &format!("duplicate SQL name `{name}`"),
                ));
            }
        }
        let mut foreign_keys = HashSet::new();
        for relation in &model.relations {
            let span = &locations[&(model.name.clone(), relation.name.clone())];
            let target = schema
                .models
                .iter()
                .find(|m| m.name == relation.target)
                .expect("validated model name");
            if let Some(message) = relation_error(model, target, relation) {
                return Err(diagnostic(source, span.clone(), &message));
            }
            if let Some(link) = &relation.join {
                if link.local_column == "a"
                    && [
                        link.table.clone(),
                        crate::postgres::derived_name(
                            std::slice::from_ref(&link.table),
                            "reverse_idx",
                        ),
                        crate::postgres::derived_name(std::slice::from_ref(&link.table), "pkey"),
                    ]
                    .iter()
                    .any(|n| !namespace.insert(n.clone()))
                {
                    return Err(diagnostic(
                        source,
                        span.clone(),
                        "implicit junction table name collides with another schema object",
                    ));
                }
            }
            if !relation.fields.is_empty()
                && !foreign_keys.insert(crate::postgres::foreign_key_name(model, relation))
            {
                return Err(diagnostic(source, span.clone(), "duplicate foreign key"));
            }
        }
    }
    Ok(())
}
