//! Loopback Studio server. Every data operation requires the per-session bearer.
mod db;
use super::Result;
use gondra::migration;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    op: String,
    table: Option<String>,
    search: Option<String>,
    filter: Option<String>,
    value: Option<String>,
    sort: Option<String>,
    #[serde(default)]
    desc: bool,
    limit: Option<u32>,
    offset: Option<u32>,
    #[serde(default)]
    key: BTreeMap<String, String>,
    version: Option<String>,
    #[serde(default)]
    changes: BTreeMap<String, Option<String>>,
    confirm: Option<String>,
}
struct ApiError(u16, String);
type ApiResult<T> = std::result::Result<T, ApiError>;
impl ApiError {
    fn invalid(message: &str) -> Self {
        Self(400, message.into())
    }
}
impl From<postgres::Error> for ApiError {
    fn from(e: postgres::Error) -> Self {
        if let Some(db) = e.as_db_error() {
            let code = db.code().code();
            let (status, message) = match code {
                "42501" => (403, "The database role lacks permission for this operation"),
                "23505" => (409, "This change conflicts with a unique key"),
                "23503" => (409, "This change conflicts with a related record"),
                "40001" | "40P01" | "55P03" => {
                    (409, "A concurrent transaction changed this record")
                }
                "57014" => (408, "The database operation timed out"),
                _ if code.starts_with("22") || code.starts_with("23") => (
                    400,
                    "The field value violates its PostgreSQL type or constraint",
                ),
                _ => (500, "The database could not complete this operation"),
            };
            Self(status, format!("{message} ({code})"))
        } else {
            Self(503, "PostgreSQL connection unavailable".into())
        }
    }
}
fn header<'a>(r: &'a Request, name: &'static str) -> Option<&'a str> {
    r.headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}
fn send(r: Request, status: u16, content: &str, body: Vec<u8>) {
    let mut response = Response::from_data(body).with_status_code(status);
    for (k,v) in [("Content-Type",content),("Cache-Control","no-store"),("Referrer-Policy","no-referrer"),("X-Content-Type-Options","nosniff"),("Content-Security-Policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")]{
        response.add_header(Header::from_bytes(k,v).expect("static header"));
    }
    let _ = r.respond(response);
}
fn error(r: Request, e: ApiError) {
    send(
        r,
        e.0,
        "application/json",
        json!({"error":e.1}).to_string().into_bytes(),
    )
}
fn api(
    r: &mut Request,
    client: &mut postgres::Client,
    key: &str,
    env: &str,
    write: bool,
    origin: &str,
) -> ApiResult<Vec<u8>> {
    if header(r, "Authorization") != Some(key) {
        return Err(ApiError(
            401,
            "Open the session link printed by gondra studio to sign in.".into(),
        ));
    }
    if header(r, "Content-Type").is_none_or(|s| s.split(';').next() != Some("application/json")) {
        return Err(ApiError(415, "Send JSON to the Studio API".into()));
    }
    const MAX: u64 = 1_048_576;
    let mut body = Vec::new();
    r.as_reader()
        .take(MAX + 1)
        .read_to_end(&mut body)
        .map_err(|_| ApiError::invalid("Could not read request"))?;
    if body.len() as u64 > MAX {
        return Err(ApiError(413, "Request exceeds Studio's 1 MiB limit".into()));
    }
    let input: Input =
        serde_json::from_slice(&body).map_err(|_| ApiError::invalid("Invalid Studio request"))?;
    if matches!(input.op.as_str(), "update" | "delete") && header(r, "Origin") != Some(origin) {
        return Err(ApiError(
            403,
            "Edits require the local Studio origin".into(),
        ));
    }
    if client.is_closed() {
        *client = migration::connect_unlocked(env)
            .map_err(|_| ApiError(503, "Could not reconnect to PostgreSQL".into()))?;
    }
    Ok(db::dispatch(client, &input, write)?
        .to_string()
        .into_bytes())
}
pub fn inspect(env: &str) -> Result<serde_json::Value> {
    let mut client = migration::connect_unlocked(env)?;
    let mut tx = client.build_transaction().read_only(true).start()?;
    let result = db::catalog(&mut tx, false).map_err(|error| error.1)?;
    tx.commit()?;
    Ok(result)
}

pub fn serve(env: &str, port: u16, write: bool, as_json: bool) -> Result<()> {
    let mut client = migration::connect_unlocked(env)?;
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| "could not create a Studio session")?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let bearer = format!("Bearer {token}");
    let server =
        Server::http(("127.0.0.1", port)).map_err(|e| format!("could not start Studio: {e}"))?;
    let address = server
        .server_addr()
        .to_ip()
        .ok_or("invalid Studio address")?
        .to_string();
    let origin = format!("http://{address}");
    let url = format!("{origin}/#session={token}");
    if as_json {
        println!("{}", json!({"ok":true,"data":{"url":url,"writable":write}}));
    } else {
        println!("Open Gondra Studio at {url}");
    }
    std::io::stdout().flush()?;
    for mut req in server.incoming_requests() {
        if header(&req, "Host") != Some(address.as_str())
            || header(&req, "Origin").is_some_and(|o| o != origin)
        {
            error(req, ApiError(403, "Invalid Studio origin".into()));
            continue;
        }
        match (req.method(), req.url()) {
            (&Method::Get, "/") => send(
                req,
                200,
                "text/html; charset=utf-8",
                include_bytes!("studio/index.html").to_vec(),
            ),
            (&Method::Get, "/studio.js") => send(
                req,
                200,
                "text/javascript; charset=utf-8",
                include_bytes!("studio/studio.js").to_vec(),
            ),
            (&Method::Get, "/studio.css") => send(
                req,
                200,
                "text/css; charset=utf-8",
                include_bytes!("studio/studio.css").to_vec(),
            ),
            (&Method::Get, "/gondra-mark.png") => send(
                req,
                200,
                "image/png",
                include_bytes!("studio/gondra-mark.png").to_vec(),
            ),
            (&Method::Post, "/api") => {
                match api(&mut req, &mut client, &bearer, env, write, &origin) {
                    Ok(body) => send(req, 200, "application/json", body),
                    Err(e) => error(req, e),
                }
            }
            _ => error(req, ApiError(404, "Unknown Studio route".into())),
        }
    }
    Ok(())
}
