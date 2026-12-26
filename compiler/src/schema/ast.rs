use std::ops::Range;

pub(super) type Span = Range<usize>;

#[derive(Debug)]
pub(super) struct Located<T> {
    pub value: T,
    pub span: Span,
}

pub(super) enum Declaration {
    Model(Located<String>, Vec<Member>),
    Enum(Located<String>, Vec<Located<String>>),
    Generator(Located<String>, Vec<(Located<String>, Located<Value>)>),
    Datasource(Located<String>, Vec<(Located<String>, Located<Value>)>),
}

pub(super) enum Member {
    Field(AstField),
    Index(Located<String>, Vec<Located<String>>, Option<String>),
    Map(Located<String>),
}

pub(super) struct AstField {
    pub name: Located<String>,
    pub kind: Located<String>,
    pub nullable: bool,
    pub list: bool,
    pub attributes: Vec<Attribute>,
}

pub(super) struct Attribute {
    pub name: Located<String>,
    pub argument: Option<Located<Value>>,
}

#[derive(Debug)]
pub(super) enum Value {
    String(String),
    Number(String),
    Name(String),
    Call(String, Option<String>),
    Named(Option<String>, Vec<(Located<String>, Argument)>),
}

#[derive(Debug)]
pub(super) enum Argument {
    Fields(Vec<Located<String>>),
    Action(Located<String>),
}
