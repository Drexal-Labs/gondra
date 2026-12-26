use super::*;

pub(super) fn write(out: &mut String, schema: &Schema, owner: &Model) -> Result<(), String> {
    for rel in &owner.relations {
        let target = schema
            .models
            .iter()
            .find(|m| m.name == rel.target)
            .ok_or_else(|| format!("unknown relation target {}", rel.target))?;
        let (local_keys, target_keys) = if rel.fields.is_empty() {
            let mut inverses = target
                .relations
                .iter()
                .filter(|r| r.target == owner.name && !r.fields.is_empty());
            let inverse = inverses
                .next()
                .ok_or_else(|| format!("missing inverse of {}.{}", owner.name, rel.name))?;
            if inverses.next().is_some() {
                return Err(format!("ambiguous inverse of {}.{}", owner.name, rel.name));
            }
            (&inverse.references, &inverse.fields)
        } else {
            (&rel.fields, &rel.references)
        };
        let target_fields = target_keys
            .iter()
            .map(|key| {
                target
                    .fields
                    .iter()
                    .find(|f| &f.name == key)
                    .ok_or_else(|| format!("unknown relation key {key}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let target_name = exported(&target.name);
        let model = exported(&owner.name);
        let relation = exported(&rel.name);
        let table = format!("table{target_name}");
        let projection = go_string(
            &target
                .fields
                .iter()
                .map(|f| format!("target.{}", postgres::column(f)))
                .collect::<Vec<_>>()
                .join(", "),
        );
        let pk = target
            .fields
            .iter()
            .find(|f| f.id)
            .ok_or_else(|| format!("{} has no primary key", target.name))?;
        let primary = go_string(&postgres::column(pk));
        let columns = target_fields
            .iter()
            .map(|f| go_string(&postgres::column(f)))
            .collect::<Vec<_>>()
            .join(", ");
        let types = target_fields
            .iter()
            .map(|f| postgres::sql_type(f).map(|v| go_string(&v)))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let key = local_keys
            .iter()
            .map(|k| format!("parent.{}", exported(k)))
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out,r#"
// Load{relation} populates {model}.{relation} for all supplied parents in batches.
func (m *{model}Client) Load{relation}(ctx context.Context, parents ...*{model}) error {{
    keys := make([][]any,len(parents))
    for i, parent := range parents {{
        if parent == nil {{ return fmt.Errorf("nil parent passed to Load{relation}") }}
        keys[i] = []any{{{key}}}
    }}
    matches, err := rt.LoadRelated(ctx, m.executor, {table}, {projection}, {primary}, []string{{{columns}}}, []string{{{types}}}, keys, scan{target_name})
    if err != nil {{ return err }}
    for i, parent := range parents {{"#).unwrap();
        if rel.list {
            writeln!(out,"parent.{relation} = matches[i]\nif parent.{relation} == nil {{ parent.{relation} = make([]*{target_name}, 0) }}").unwrap();
        } else {
            writeln!(out,"parent.{relation} = nil\nif len(matches[i]) > 0 {{ parent.{relation} = matches[i][0] }}").unwrap();
        }
        out.push_str("}\nreturn nil\n}\n");
    }
    Ok(())
}
