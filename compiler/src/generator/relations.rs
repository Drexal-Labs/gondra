use super::*;

fn field<'a>(model: &'a Model, key: &str) -> Result<&'a Field, String> {
    model
        .fields
        .iter()
        .find(|f| f.name == key)
        .ok_or_else(|| format!("unknown field {}.{key}", model.name))
}
fn db_columns(fields: &[&Field]) -> String {
    fields
        .iter()
        .map(|f| go_string(&postgres::column(f)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn write(out: &mut String, schema: &Schema, owner: &Model) -> Result<(), String> {
    for rel in &owner.relations {
        let target = schema
            .models
            .iter()
            .find(|m| m.name == rel.target)
            .ok_or_else(|| format!("unknown target {}", rel.target))?;
        let (local, remote) = if rel.join.is_some() {
            (owner.primary_fields(), target.primary_fields())
        } else {
            let (from, to) = if rel.fields.is_empty() {
                let other = target
                    .relations
                    .iter()
                    .find(|r| {
                        r.target == owner.name && r.label == rel.label && !r.fields.is_empty()
                    })
                    .ok_or_else(|| format!("missing inverse of {}.{}", owner.name, rel.name))?;
                (&other.references, &other.fields)
            } else {
                (&rel.fields, &rel.references)
            };
            (
                from.iter()
                    .map(|k| field(owner, k))
                    .collect::<Result<Vec<_>, _>>()?,
                to.iter()
                    .map(|k| field(target, k))
                    .collect::<Result<Vec<_>, _>>()?,
            )
        };
        let name = exported(&owner.name);
        let child = exported(&target.name);
        let link = exported(&rel.name);
        let shape = format!("relation{name}_{link}");
        let local_cols = db_columns(&local);
        let remote_cols = db_columns(&remote);
        let local_values = local
            .iter()
            .map(|f| format!("parent.{}", exported(&f.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let join = rel
            .join
            .as_ref()
            .map(|j| {
                format!(
                    ",Join:{},JoinLocal:{},JoinRemote:{}",
                    go_string(&postgres::ident(&j.table)),
                    go_string(&postgres::ident(&j.local_column)),
                    go_string(&postgres::ident(&j.target_column))
                )
            })
            .unwrap_or_default();
        let to_types = if rel.join.is_some() { &local } else { &remote };
        let types = to_types
            .iter()
            .map(|f| postgres::sql_type(f).map(|t| go_string(&t)))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        let projection = go_string(
            &target
                .fields
                .iter()
                .map(|f| format!("target.{}", postgres::column(f)))
                .collect::<Vec<_>>()
                .join(", "),
        );
        let primary = go_string(
            &target
                .primary_fields()
                .iter()
                .map(|f| postgres::column(f))
                .collect::<Vec<_>>()
                .join(", target."),
        );
        writeln!(out,r#"
var {shape} = rt.Relation{{Table:table{child},Local:[]string{{{local_cols}}},Remote:[]string{{{remote_cols}}}{join}}}

func (filters{name}) Has{link}(filters ...{child}Predicate) {name}Predicate {{
    return {name}Predicate{{rt.Predicate{{Op:"RELATION", Value:rt.RelatedFilter{{Relation:{shape}, Filters:predicates{child}(filters)}}}}}}
}}

func (q *{name}Query) With{link}() *{name}Query {{
    model:=&{name}Client{{q.executor}}
    q.includes=append(q.includes,model.Load{link})
    return q
}}

// Load{link} populates {name}.{link} for all supplied parents in batches.
func (m *{name}Client) Load{link}(ctx context.Context,parents ...*{name}) error {{
    keys:=make([][]any,len(parents))
    for i,parent:=range parents {{
        if parent==nil{{return fmt.Errorf("nil parent passed to Load{link}")}}
        keys[i]=[]any{{{local_values}}}
    }}
    matches,err:=rt.LoadRelated(ctx,m.executor,table{child},{projection},{primary},{shape}.Remote,[]string{{{types}}},keys,scan{child},{shape})
    if err!=nil{{return err}}
    for i,parent:=range parents {{"#).unwrap();
        if rel.list {
            writeln!(out,"parent.{link}=matches[i]\nif parent.{link}==nil{{parent.{link}=make([]*{child},0)}}").unwrap();
        } else {
            writeln!(
                out,
                "parent.{link}=nil\nif len(matches[i])>0{{parent.{link}=matches[i][0]}}"
            )
            .unwrap();
        }
        out.push_str("}\nreturn nil\n}\n");

        if rel.join.is_some() {
            let target_id = exported(&remote[0].name);
            for (action, attach) in [("Link", true), ("Unlink", false)] {
                writeln!(out,r#"
func (m *{name}Client) {action}{link}(ctx context.Context,parent *{name},targets ...*{child}) error {{
    if parent==nil {{return fmt.Errorf("missing {name} record")}}
    values:=make([]any,len(targets))
    for i,t:=range targets{{if t==nil{{return fmt.Errorf("missing {child} record")}};values[i]=t.{target_id}}}
    return rt.SetLinks(ctx,m.executor,{shape},{attach},{local_values},values)
}}"#).unwrap();
            }
        }
        for action in ["Create", "Update"] {
            writeln!(out,"\nfunc (b *{name}{action}) Create{link}(builder *{child}Create) *{name}{action} {{").unwrap();
            if !rel.fields.is_empty() {
                writeln!(out,"b.nested.Before=append(b.nested.Before,func(ctx context.Context,tx rt.Executor,values *changes{name})error{{\nif builder==nil{{return fmt.Errorf(\"missing {child} create builder\")}}\ncreated,err:=builder.saveOn(ctx,tx);if err!=nil{{return err}}").unwrap();
                for (a, b) in local.iter().zip(&remote) {
                    let i = owner.fields.iter().position(|f| f.name == a.name).unwrap();
                    writeln!(
                        out,
                        "values.set[{i}],values.values[{i}]=true,created.{}",
                        exported(&b.name)
                    )
                    .unwrap();
                }
                out.push_str("return nil\n})\nreturn b\n}\n");
            } else {
                writeln!(out,"b.nested.After=append(b.nested.After,func(ctx context.Context,tx rt.Executor,parent *{name})error{{\nif builder==nil{{return fmt.Errorf(\"missing {child} create builder\")}}\nchildBuilder:=*builder").unwrap();
                if rel.join.is_none() {
                    for (a, b) in local.iter().zip(&remote) {
                        let i = target.fields.iter().position(|f| f.name == b.name).unwrap();
                        writeln!(
                            out,
                            "childBuilder.set[{i}],childBuilder.values[{i}]=true,parent.{}",
                            exported(&a.name)
                        )
                        .unwrap();
                    }
                }
                out.push_str("record,err:=childBuilder.saveOn(ctx,tx);if err!=nil{return err}\n");
                if rel.join.is_some() {
                    writeln!(out,"if err:=(&{name}Client{{tx}}).Link{link}(ctx,parent,record);err!=nil{{return err}}").unwrap();
                }
                if rel.list {
                    writeln!(out, "parent.{link}=append(parent.{link},record)").unwrap();
                } else {
                    writeln!(out, "parent.{link}=record").unwrap();
                }
                out.push_str("return nil\n})\nreturn b\n}\n");
            }
        }
        let mut detach = String::new();
        if rel.nullable && !rel.fields.is_empty() {
            let pk = owner
                .primary_fields()
                .iter()
                .map(|f| {
                    format!(
                        "{{Column:{},Op:\"=\",Value:parent.{}}}",
                        go_string(&postgres::column(f)),
                        exported(&f.name)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(detach,"ok,err:=rt.DetachForDelete(ctx,tx,table{name},table{child},{shape}.Local,[]rt.Predicate{{{pk}}},scoped);if err!=nil || !ok{{return err}}").unwrap();
            for f in &local {
                writeln!(detach, "parent.{}=nil", exported(&f.name)).unwrap();
            }
            writeln!(detach, "parent.{link}=nil").unwrap();
        }
        writeln!(out,r#"
func (b *{name}Update) Update{link}(change func(*{child}UpdateMany),filters ...{child}Predicate) *{name}Update {{
    b.nested.After=append(b.nested.After,func(ctx context.Context,tx rt.Executor,parent *{name})error{{
        if change==nil{{return fmt.Errorf("missing {link} update callback")}}
        q:=(&{child}Client{{tx}}).UpdateMany(filters...)
        q.filters=append(q.filters,{shape}.Scope({local_values})...)
        change(q)
        _,err:=q.Save(ctx);return err
    }})
    return b
}}

func (b *{name}Update) Delete{link}(filters ...{child}Predicate) *{name}Update {{
    b.nested.After=append(b.nested.After,func(ctx context.Context,tx rt.Executor,parent *{name})error{{
        scoped:=append(predicates{child}(filters),{shape}.Scope({local_values})...)
        {detach}
        sql,args,err:=rt.Delete(table{child},"",scoped)
        if err!=nil{{return err}};_,err=tx.Exec(ctx,sql,args...);return rt.Translate(err)
    }})
    return b
}}"#).unwrap();
    }
    Ok(())
}
