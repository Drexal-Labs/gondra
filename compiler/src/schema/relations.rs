use std::collections::{HashMap, HashSet};

use super::ast::{AstField, Span, Value};
use super::{diagnostic, Model, Relation, Schema};

pub(super) fn relation(source: &str, field: AstField) -> Result<Relation, String> {
    let mut relation = Relation {
        name: field.name.value,
        target: field.kind.value,
        nullable: field.nullable,
        list: field.list,
        fields: vec![],
        references: vec![],
    };
    if field.list && field.attributes.is_empty() {
        return Ok(relation);
    }
    if field.list || field.attributes.len() != 1 || field.attributes[0].name.value != "relation" {
        return Err(diagnostic(source, field.name.span,"an owning relation requires @relation(fields: [...], references: [...]); an inverse list takes no attributes"));
    }
    let attr = field.attributes.into_iter().next().unwrap();
    let Some(Value::Named(arguments)) = attr.argument.map(|arg| arg.value) else {
        return Err(diagnostic(
            source,
            attr.name.span,
            "@relation requires fields and references",
        ));
    };
    for (key, values) in arguments {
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
    (key.len() == 1
        && model
            .fields
            .iter()
            .any(|f| f.name == key[0] && (f.id || f.unique)))
        || model.indexes.iter().any(|i| i.unique && i.fields == key)
}

fn relation_error(model: &Model, target: &Model, relation: &Relation) -> Option<String> {
    if relation.list {
        if target
            .relations
            .iter()
            .filter(|r| !r.list && r.target == model.name)
            .count()
            != 1
        {
            return Some(
                "inverse list needs exactly one matching owning relation on the target".into(),
            );
        }
        if model
            .relations
            .iter()
            .filter(|r| r.list && r.target == relation.target)
            .count()
            != 1
        {
            return Some("multiple inverse lists refer to the same owning relation".into());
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

pub(super) fn validate(
    source: &str,
    schema: &Schema,
    locations: &HashMap<(String, String), Span>,
) -> Result<(), String> {
    let mut namespace = schema
        .models
        .iter()
        .map(|m| super::snake_case(&m.name))
        .collect::<HashSet<_>>();
    namespace.extend(schema.enums.iter().map(|e| super::snake_case(&e.name)));
    for model in &schema.models {
        let model_span = &locations[&(model.name.clone(), String::new())];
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
            if !index_columns.insert((&index.fields, index.unique))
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
            if !relation.list
                && !foreign_keys.insert(crate::postgres::foreign_key_name(model, relation))
            {
                return Err(diagnostic(source, span.clone(), "duplicate foreign key"));
            }
        }
    }
    Ok(())
}
