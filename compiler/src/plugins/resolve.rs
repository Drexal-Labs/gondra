use super::*;
use std::collections::BTreeSet;

pub(super) fn parse_spec(spec: &str) -> Result<(String, VersionReq)> {
    let rest = spec
        .strip_prefix('@')
        .ok_or("expected a namespaced plugin such as @gondra/generator-openapi")?;
    let (base, constraint) = rest.split_once('@').map_or((rest, "*"), |(n, r)| (n, r));
    let name = format!("@{base}");
    valid_name(&name)?;
    let req = if let Ok(version) = Version::parse(constraint) {
        VersionReq::parse(&format!("={version}"))?
    } else {
        VersionReq::parse(constraint)
            .map_err(|_| format!("invalid version requirement {constraint:?}"))?
    };
    Ok((name, req))
}

fn visit(
    name: &str,
    lock: &Lockfile,
    active: &mut BTreeSet<String>,
    done: &mut BTreeSet<String>,
) -> Result<()> {
    if done.contains(name) {
        return Ok(());
    }
    if !active.insert(name.into()) {
        return Err(format!("plugin dependency cycle through {name}").into());
    }
    let pkg = lock
        .packages
        .get(name)
        .ok_or_else(|| format!("missing locked plugin {name}"))?;
    for (dep, req) in &pkg.release.metadata.dependencies {
        require(lock, dep, req)?;
        visit(dep, lock, active, done)?;
    }
    active.remove(name);
    done.insert(name.into());
    Ok(())
}
fn require(lock: &Lockfile, name: &str, req: &VersionReq) -> Result<()> {
    valid_name(name)?;
    if lock
        .packages
        .get(name)
        .is_some_and(|p| req.matches(&p.version))
    {
        return Ok(());
    }
    Err(format!("plugin lockfile does not satisfy {name} {req}").into())
}
pub(super) fn reachable(lock: &Lockfile) -> Result<BTreeSet<String>> {
    if lock.packages.len() > 128 {
        return Err("plugin graph is limited to 128 packages".into());
    }
    let mut done = BTreeSet::new();
    let mut active = BTreeSet::new();
    for (name, req) in &lock.roots {
        require(lock, name, req)?;
        visit(name, lock, &mut active, &mut done)?;
    }
    Ok(done)
}
pub(super) fn validate_lock(lock: &Lockfile) -> Result<()> {
    if reachable(lock)?.len() != lock.packages.len() {
        return Err("plugin lockfile contains unreachable dependencies".into());
    }
    Ok(())
}

pub(super) fn select(
    index: &registry::Index,
    current: &Lockfile,
    requested: &str,
) -> Result<Selection> {
    let version = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let mut attempts = 0;
    let solver = Solver {
        index,
        current,
        requested,
        version,
    };
    solver.search(&Selection::new(), &mut attempts)
}
struct Solver<'a> {
    index: &'a registry::Index,
    current: &'a Lockfile,
    requested: &'a str,
    version: Version,
}
impl Solver<'_> {
    fn search(&self, chosen: &Selection, attempts: &mut usize) -> Result<Selection> {
        *attempts += 1;
        if *attempts > 8192 || chosen.len() > 128 {
            return Err("plugin dependency resolution limit exceeded".into());
        }
        let mut reqs: BTreeMap<&str, Vec<&VersionReq>> = BTreeMap::new();
        for (name, req) in &self.current.roots {
            reqs.entry(name).or_default().push(req);
        }
        for p in chosen.values() {
            for (name, req) in &p.release.metadata.dependencies {
                reqs.entry(name).or_default().push(req);
            }
        }
        for (name, p) in chosen {
            if !reqs
                .get(name.as_str())
                .is_some_and(|rs| rs.iter().all(|r| r.matches(&p.version)))
            {
                return Err(format!("incompatible constraints for {name}").into());
            }
        }
        let Some((name, requirements)) = reqs
            .into_iter()
            .find(|(name, _)| !chosen.contains_key(*name))
        else {
            let trial = Lockfile {
                format: 1,
                roots: self.current.roots.clone(),
                packages: chosen.clone(),
            };
            validate_lock(&trial)?;
            return Ok(chosen.clone());
        };
        valid_name(name)?;
        let versions = self
            .index
            .packages
            .get(name)
            .ok_or_else(|| format!("plugin {name} is absent from the registry"))?;
        let mut candidates = versions
            .iter()
            .rev()
            .filter(|(v, r)| {
                requirements.iter().all(|req| req.matches(v))
                    && r.metadata.gondra.matches(&self.version)
                    && r.metadata.kind == APPROVED
            })
            .collect::<Vec<_>>();
        if name != self.requested {
            if let Some(old) = self.current.packages.get(name) {
                candidates.sort_by_key(|(v, _)| *v != &old.version);
            }
        }
        let mut last = None;
        for (version, release) in candidates {
            // A version already locked by this project cannot change content.
            if self
                .current
                .packages
                .get(name)
                .is_some_and(|old| old.version == *version && old.release.sha256 != release.sha256)
            {
                return Err(
                    format!("immutable plugin release {name}@{version} changed checksum").into(),
                );
            }
            let mut next = chosen.clone();
            next.insert(
                name.into(),
                Locked {
                    version: version.clone(),
                    release: release.clone(),
                },
            );
            match self.search(&next, attempts) {
                Ok(solution) => return Ok(solution),
                Err(err) => last = Some(err),
            }
            if *attempts > 8192 {
                break;
            }
        }
        if let Some(err) = last {
            return Err(err);
        }
        let constraints = requirements
            .iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join(" and ");
        Err(format!(
            "no approved {name} release satisfies {constraints} on Gondra {}",
            self.version
        )
        .into())
    }
}
