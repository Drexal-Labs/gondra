use super::*;

pub(super) fn write(out: &mut String, model: &Model) -> Result<(), String> {
    let name = exported(&model.name);
    let table = go_string(&postgres::table(model));
    let cols: Vec<String> = model.fields.iter().map(postgres::column).collect();
    let projection = cols.join(", ");
    let columns = go_string(&projection);
    let id = model
        .fields
        .iter()
        .find(|f| f.id)
        .ok_or_else(|| format!("{} has no primary key", model.name))?;
    let primary = go_string(&postgres::column(id));
    writeln!(out, "\ntype {name} struct {{").unwrap();
    for field in &model.fields {
        let opt = if field.nullable { "*" } else { "" };
        writeln!(out, "{} {opt}{}", exported(&field.name), go_type(field)).unwrap();
    }
    for rel in &model.relations {
        let list = if rel.list { "[]" } else { "" };
        writeln!(
            out,
            "{} {list}*{}",
            exported(&rel.name),
            exported(&rel.target)
        )
        .unwrap();
    }
    let scan = model
        .fields
        .iter()
        .map(|f| format!("&result.{}", exported(&f.name)))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        out,
        r#"}}

type {name}Client struct {{ executor rt.Executor }}

func scan{name}(row rt.Scanner, extra ...any) (*{name}, error) {{
    var result {name}
    dest := append([]any{{{scan}}}, extra...)
    if err := row.Scan(dest...); err != nil {{ return nil, rt.Translate(err) }}
    return &result, nil
}}
"#
    )
    .unwrap();

    let table_name = format!("table{name}");
    let column_names = format!("columns{name}");
    writeln!(
        out,
        "\nconst {table_name} = {table}\nconst {column_names} = {columns}"
    )
    .unwrap();
    let template = |s: &str| {
        s.replace("«MODEL»", &name)
            .replace("«TABLE»", &table_name)
            .replace("«COLUMNS»", &column_names)
            .replace("«PRIMARY»", &primary)
            .replace("«IDTYPE»", &go_type(id))
    };
    let fields = cols
        .iter()
        .map(|s| go_string(s))
        .collect::<Vec<_>>()
        .join(", ");
    let total = model.fields.len();
    writeln!(
        out,
        r#"
type changes{name} struct {{
    set [{total}]bool
    values [{total}]any
}}

func (b *changes{name}) columns() ([]string, []any) {{
    fields := [...]string{{{fields}}}
    var columns []string
    var args []any
    for i, set := range b.set {{
        if set {{
            columns = append(columns, fields[i])
            args = append(args, b.values[i])
        }}
    }}
    return columns, args
}}

type {name}Create struct {{
    changes{name}
    executor rt.Executor
    conflict []string
}}

func (m *{name}Client) Create() *{name}Create {{ return &{name}Create{{executor:m.executor}} }}

func (b *{name}Create) statement() (rt.Statement, error) {{"#
    )
    .unwrap();
    for (i, f) in model
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.nullable && f.default.is_none())
    {
        let message = go_string(&format!("{}.{} is required", model.name, f.name));
        writeln!(
            out,
            "if !b.set[{i}] {{ return rt.Statement{{}}, fmt.Errorf({message}) }}"
        )
        .unwrap();
    }
    writeln!(
        out,
        r#"
    columns, args := b.columns()
    if len(b.conflict)>0 {{
        sql, err := rt.Upsert({table_name}, {column_names}, b.conflict, columns)
        return rt.Statement{{SQL:sql, Args:args}}, err
    }}
    return rt.Statement{{SQL:rt.Insert({table_name}, columns, {column_names}), Args:args}}, nil
}}

func (b *{name}Create) Save(ctx context.Context) (*{name}, error) {{
    statement, err := b.statement()
    if err != nil {{ return nil, err }}
    return scan{name}(b.executor.QueryRow(ctx, statement.SQL, statement.Args...))
}}

// CreateMany submits the supplied builders in one PostgreSQL batch.
func (m *{name}Client) CreateMany(ctx context.Context, builders ...*{name}Create) ([]*{name}, error) {{
    statements := make([]rt.Statement,len(builders))
    for i,b := range builders {{
        if b == nil {{ return nil, fmt.Errorf("nil create builder at index %d", i) }}
        statement, err := b.statement()
        if err != nil {{ return nil, err }}
        statements[i] = statement
    }}
    return rt.BatchReturning(ctx,m.executor,statements,scan{name})
}}

type {name}FindUnique struct {{ executor rt.Executor }}
type {name}Upsert struct {{ executor rt.Executor }}
func (m *{name}Client) FindUnique() *{name}FindUnique {{ return &{name}FindUnique{{m.executor}} }}
func (m *{name}Client) Upsert() *{name}Upsert {{ return &{name}Upsert{{m.executor}} }}
"#
    )
    .unwrap();
    for (i, f) in model.fields.iter().enumerate() {
        let field = exported(&f.name);
        let column = postgres::column(f);
        let quoted = go_string(&column);
        let ty = go_type(f);
        if f.id || f.unique {
            let sql = go_string(&format!(
                "SELECT {projection} FROM {} WHERE {column} = $1",
                postgres::table(model)
            ));
            writeln!(
                out,
                r#"
func (q *{name}FindUnique) By{field}(ctx context.Context, value {ty}) (*{name}, error) {{
    return scan{name}(q.executor.QueryRow(ctx, {sql}, value))
}}

func (m *{name}Upsert) By{field}(value {ty}) *{name}Create {{
    b := &{name}Create{{executor:m.executor, conflict:[]string{{{quoted}}}}}
    return b.Set{field}(value)
}}"#
            )
            .unwrap();
        }
        for operation in ["Create", "Update", "UpdateMany"] {
            writeln!(
                out,
                r#"
func (b *{name}{operation}) Set{field}(value {ty}) *{name}{operation} {{
    b.set[{i}], b.values[{i}] = true, value
    return b
}}"#
            )
            .unwrap();
            if f.nullable {
                writeln!(
                    out,
                    r#"
func (b *{name}{operation}) Set{field}Null() *{name}{operation} {{
    b.set[{i}], b.values[{i}] = true, nil
    return b
}}"#
                )
                .unwrap();
            }
        }
    }
    write_composite_selectors(out, model, &name, &projection)?;
    write_predicates(out, model, &name);
    out.push_str(&template(include_str!("queries.go.tmpl")));
    out.push_str(&template(include_str!("mutations.go.tmpl")));
    Ok(())
}

fn write_composite_selectors(
    out: &mut String,
    model: &Model,
    name: &str,
    projection: &str,
) -> Result<(), String> {
    let mut methods = model
        .fields
        .iter()
        .filter(|f| f.unique || f.id)
        .map(|f| exported(&f.name))
        .collect::<HashSet<_>>();
    for index in model.indexes.iter().filter(|x| x.unique) {
        let mut params = Vec::new();
        let mut clauses = Vec::new();
        let mut keys = Vec::new();
        let mut setters = Vec::new();
        let mut values = Vec::new();
        for (i, key) in index.fields.iter().enumerate() {
            let field = model
                .fields
                .iter()
                .find(|f| f.name == *key)
                .ok_or_else(|| format!("invalid index field {key}"))?;
            params.push(format!("value{i} {}", go_type(field)));
            keys.push(go_string(&postgres::column(field)));
            setters.push(format!("Set{}(value{i})", exported(key)));
            values.push(format!("value{i}"));
            clauses.push(format!("{} = ${}", postgres::column(field), i + 1));
        }
        let method = index
            .fields
            .iter()
            .map(|f| exported(f))
            .collect::<Vec<_>>()
            .join("And");
        if !methods.insert(method.clone()) {
            if index.fields.len() == 1 {
                continue;
            }
            return Err(format!(
                "duplicate generated unique selector {name}.By{method}"
            ));
        }
        let sql = go_string(&format!(
            "SELECT {projection} FROM {} WHERE {}",
            postgres::table(model),
            clauses.join(" AND ")
        ));
        writeln!(out,"\nfunc (q *{name}FindUnique) By{method}(ctx context.Context, {}) (*{name}, error) {{\nreturn scan{name}(q.executor.QueryRow(ctx, {sql}, {}))\n}}",params.join(", "),values.join(", ")).unwrap();
        let keys = keys.join(", ");
        let setters = setters.join(".");
        let params = params.join(", ");
        writeln!(
            out,
            r#"
func (m *{name}Upsert) By{method}({params}) *{name}Create {{
    b := &{name}Create{{executor:m.executor, conflict:[]string{{{keys}}}}}
    return b.{setters}
}}"#
        )
        .unwrap();
    }
    Ok(())
}

pub(super) fn operators(f: &Field) -> Vec<(&'static str, &'static str)> {
    let mut ops = vec![("EQ", "="), ("NE", "<>")];
    if !f.list {
        ops.push(("In", "IN"));
        if !matches!(f.kind.as_str(), "Boolean" | "JSON") {
            ops.extend([("LT", "<"), ("LTE", "<="), ("GT", ">"), ("GTE", ">=")]);
        }
        if f.kind == "String" {
            ops.extend([("Like", "LIKE"), ("ILike", "ILIKE")]);
        }
    }
    ops
}

fn write_predicates(out: &mut String, model: &Model, name: &str) {
    writeln!(
        out,
        r#"
type {name}Predicate struct {{ predicate rt.Predicate }}
type {name}Ordering struct {{ order rt.Order }}
type filters{name} struct{{}}
type ordering{name} struct{{}}
var {name}Where filters{name}
var {name}By ordering{name}

func predicates{name}(filters []{name}Predicate) []rt.Predicate {{
    result := make([]rt.Predicate, len(filters))
    for i, filter := range filters {{ result[i] = filter.predicate }}
    return result
}}"#
    )
    .unwrap();
    for f in &model.fields {
        let field = exported(&f.name);
        let column = go_string(&postgres::column(f));
        let ty = go_type(f);
        for (suffix, op) in operators(f) {
            let arg = if suffix == "In" {
                format!("...{ty}")
            } else {
                ty.clone()
            };
            writeln!(out,"\nfunc (filters{name}) {field}{suffix}(value {arg}) {name}Predicate {{\nreturn {name}Predicate{{rt.Predicate{{Column:{column}, Op:{}, Value:value}}}}\n}}",go_string(op)).unwrap();
        }
        if f.nullable {
            for (suffix, op) in [("IsNull", "IS NULL"), ("IsNotNull", "IS NOT NULL")] {
                writeln!(out,"\nfunc (filters{name}) {field}{suffix}() {name}Predicate {{\nreturn {name}Predicate{{rt.Predicate{{Column:{column}, Op:{}}}}}\n}}",go_string(op)).unwrap();
            }
        }
        for (suffix, desc) in [("Asc", false), ("Desc", true)] {
            writeln!(out,"\nfunc (ordering{name}) {field}{suffix}() {name}Ordering {{\nreturn {name}Ordering{{rt.Order{{Column:{column}, Desc:{desc}}}}}\n}}").unwrap();
        }
    }
}
