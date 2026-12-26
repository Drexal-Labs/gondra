use super::*;

pub(super) fn numeric(f: &Field) -> bool {
    !f.list && matches!(f.kind.as_str(), "Int" | "Float" | "BigInt" | "Decimal")
}

pub(super) fn write(out: &mut String, model: &Model) {
    let name = exported(&model.name);
    writeln!(
        out,
        r#"
type {name}Field struct {{ value rt.Field[{name}] }}
var {name}Fields = struct {{"#
    )
    .unwrap();
    for f in &model.fields {
        writeln!(out, "{} {name}Field", exported(&f.name)).unwrap();
    }
    out.push_str("}{\n");
    for f in &model.fields {
        let field = exported(&f.name);
        let column = go_string(&postgres::column(f));
        writeln!(out,"{field}: {name}Field{{rt.Field[{name}]{{Column:{column}, Dest:func(row *{name}) any {{return &row.{field}}}}}}},").unwrap();
    }
    writeln!(out,r#"}}
func (q *{name}Query) Select(fields ...{name}Field) *{name}Query {{
    q.fields = nil
    for _, f := range fields {{ q.fields = append(q.fields,f.value) }}
    return q
}}
func (q *{name}Query) Distinct() *{name}Query {{q.query.Distinct=true; return q}}
func (q *{name}Query) Exists(ctx context.Context)(bool,error) {{return rt.Exists(ctx,q.executor,table{name},q.query.Predicates)}}
func (m *{name}Client) Exists(ctx context.Context, filters ...{name}Predicate)(bool,error) {{return m.FindMany(filters...).Exists(ctx)}}
type {name}Aggregate struct {{ query *{name}Query }}
func (q *{name}Query) Aggregate() *{name}Aggregate {{ return &{name}Aggregate{{q}} }}
func (m *{name}Client) Aggregate(filters ...{name}Predicate) *{name}Aggregate {{ return m.FindMany(filters...).Aggregate() }}
func (a *{name}Aggregate) Count(ctx context.Context)(int64,error) {{return a.query.Count(ctx)}}
"#).unwrap();
    for (method, op) in [("And", "AND"), ("Or", "OR")] {
        writeln!(out,"func (filters{name}) {method}(filters ...{name}Predicate) {name}Predicate {{return {name}Predicate{{rt.Predicate{{Op:{},Value:predicates{name}(filters)}}}}}}",go_string(op)).unwrap();
    }
    writeln!(out,"func (filters{name}) Not(filter {name}Predicate) {name}Predicate {{return {name}Predicate{{rt.Predicate{{Op:\"NOT\",Value:[]rt.Predicate{{filter.predicate}}}}}}}}").unwrap();
    for (i, f) in model.fields.iter().enumerate() {
        let field = exported(&f.name);
        let ty = go_type(f);
        let column = postgres::column(f);
        if !f.list && !matches!(f.kind.as_str(), "UUID" | "Boolean" | "JSON") {
            let mut agg = vec![("Min", ty.clone()), ("Max", ty.clone())];
            if numeric(f) {
                let sum = match f.kind.as_str() {
                    "Float" => "float64",
                    "Int" => "int64",
                    _ => "pgtype.Numeric",
                };
                let avg = if f.kind == "Float" {
                    "float64"
                } else {
                    "pgtype.Numeric"
                };
                agg.extend([("Sum", sum.into()), ("Avg", avg.into())]);
                for operation in ["Update", "UpdateMany"] {
                    for (action, sub) in [("Increment", false), ("Decrement", true)] {
                        writeln!(out,"func (b *{name}{operation}) {action}{field}(value {ty}) *{name}{operation} {{ b.set[{i}], b.values[{i}] = true, rt.Delta{{Value:value,Subtract:{sub}}}; return b }}").unwrap();
                    }
                }
            }
            for (method, ty) in agg {
                let expr = go_string(&format!("{}({column})", method.to_ascii_uppercase()));
                writeln!(out,"func (a *{name}Aggregate) {method}{field}(ctx context.Context)(*{ty},error) {{return rt.Scalar[*{ty}](ctx,a.query.executor,table{name},{expr},a.query.query.Predicates)}}").unwrap();
            }
        }
    }
}
