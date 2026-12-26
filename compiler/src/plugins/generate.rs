use super::*;
use gondra::schema::Field;
use std::collections::BTreeSet;

pub(super) const OWNED: &str = ".gondra-plugin-outputs.json";
type Ownership = BTreeMap<String, BTreeSet<String>>;

fn scalar(field: &Field) -> Value {
    match field.kind.as_str() {
        "String" => json!({"type":"string"}),
        "UUID" => json!({"type":"string","format":"uuid"}),
        "DateTime" => json!({"type":"string","format":"date-time"}),
        "Int" => json!({"type":"integer","format":"int32"}),
        "BigInt" => json!({"type":"integer","format":"int64"}),
        "Boolean" => json!({"type":"boolean"}),
        "Float" => json!({"type":"number","format":"double"}),
        "Decimal" => json!({"type":"number"}),
        "JSON" => json!({}),
        other => json!({"$ref":format!("#/components/schemas/{other}")}),
    }
}
fn shape(ty: Value, list: bool, nullable: bool) -> Value {
    let ty = if list {
        json!({"type":"array","items":ty})
    } else {
        ty
    };
    if nullable {
        json!({"anyOf":[ty,{"type":"null"}]})
    } else {
        ty
    }
}
fn descriptions<'a>(
    name: &'a str,
    packages: &'a BTreeMap<String, Package>,
    seen: &mut BTreeSet<&'a str>,
    all: &mut BTreeMap<String, String>,
) {
    if !seen.insert(name) {
        return;
    }
    let pkg = &packages[name];
    for dep in pkg.metadata.dependencies.keys() {
        descriptions(dep, packages, seen, all)
    }
    all.extend(pkg.descriptions.clone());
}
pub(super) fn document(
    schema: &Schema,
    name: &str,
    packages: &BTreeMap<String, Package>,
    lock: &Lockfile,
) -> Result<Vec<u8>> {
    let mut comments = BTreeMap::new();
    descriptions(name, packages, &mut BTreeSet::new(), &mut comments);
    let describe = |value: &mut Value, key: &str| {
        if let Some(text) = comments.get(key) {
            value["description"] = json!(text)
        }
    };
    let mut components = BTreeMap::new();
    for e in &schema.enums {
        let mut value = json!({"type":"string","enum":e.values});
        describe(&mut value, &e.name);
        components.insert(&e.name, value);
    }
    for model in &schema.models {
        let mut properties = BTreeMap::new();
        let mut required = Vec::new();
        for f in &model.fields {
            let mut value = shape(scalar(f), f.list, f.nullable);
            describe(&mut value, &format!("{}.{}", model.name, f.name));
            if !f.nullable {
                required.push(&f.name);
            }
            properties.insert(&f.name, value);
        }
        for r in &model.relations {
            let mut value = shape(
                json!({"$ref":format!("#/components/schemas/{}",r.target)}),
                r.list,
                r.nullable,
            );
            describe(&mut value, &format!("{}.{}", model.name, r.name));
            properties.insert(&r.name, value);
        }
        let mut value = json!({"type":"object","properties":properties,"required":required});
        describe(&mut value, &model.name);
        components.insert(&model.name, value);
    }
    let pkg = &packages[name];
    let output = json!({"openapi":"3.1.0","info":{"title":pkg.title,"version":pkg.version},"paths":{},"components":{"schemas":components},"x-gondra-plugin":{"name":name,"sha256":lock.packages[name].release.sha256}});
    let mut bytes = serde_json::to_vec_pretty(&output)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn destination(dir: &Path, name: &str) -> Result<PathBuf> {
    valid_name(name)?;
    Ok(dir.join(format!(
        "gondra-plugin.{}.openapi.json",
        name[1..].replace('/', ".")
    )))
}
fn current(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.file_type().is_file() => {
            let mut checksum = Sha256::new();
            let mut file = File::open(path)?;
            let mut buffer = [0; 8192];
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                checksum.update(&buffer[..n]);
            }
            Ok(Some(hex::encode(checksum.finalize())))
        }
        Ok(_) => Err(format!("expected a regular generated file at {}", path.display()).into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(super) fn reconcile(out: &Path, documents: BTreeMap<String, Vec<u8>>) -> Result<()> {
    let path = out.join(OWNED);
    if documents.is_empty() && !path.try_exists()? {
        return Ok(());
    }
    let _locked = guard(&out.join(".gondra-plugin-outputs.lock"))?;
    let old: Ownership = if path.try_exists()? {
        load_json(&path)?
    } else {
        Ownership::new()
    };
    let mut pending = old.clone();
    let mut final_state = Ownership::new();
    let names: BTreeSet<_> = old.keys().chain(documents.keys()).cloned().collect();
    let mut present = BTreeMap::new();
    for name in &names {
        let file = destination(out, name)?;
        let existing = current(&file)?;
        if let Some(checksum) = &existing {
            if !old.get(name).is_some_and(|known| known.contains(checksum)) {
                return Err(format!(
                    "{} already exists or was edited; move it before regenerating plugins",
                    file.display()
                )
                .into());
            }
        }
        present.insert(name.clone(), existing);
        if let Some(data) = documents.get(name) {
            let hash = digest(data);
            pending
                .entry(name.clone())
                .or_default()
                .insert(hash.clone());
            final_state.insert(name.clone(), BTreeSet::from([hash]));
        }
    }
    // The journal records both old and new hashes. A retry can recognize every
    // file even when a process exits between two atomic replacements.
    write_json(&path, &pending)?;
    for name in names {
        let file = destination(out, &name)?;
        if current(&file)? != present[&name] {
            return Err(format!("{} changed during generation", file.display()).into());
        }
        if let Some(data) = documents.get(&name) {
            if present[&name].as_ref() != final_state[&name].first() {
                atomic(&file, data)?
            }
        } else if present[&name].is_some() {
            fs::remove_file(file)?;
        }
    }
    if final_state.is_empty() {
        fs::remove_file(path)?;
    } else {
        write_json(&path, &final_state)?
    }
    Ok(())
}
