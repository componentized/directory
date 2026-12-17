//! Finds new releases in the registry and commits their WIT and metadata to the index.

use crate::config::{Config, Mapping};
use crate::data::{self, Metadata, OciRef, Origin};
use crate::decode;
use crate::http::{self, GitHub, Oci, OciLocation};
use crate::resolve::{self, Loader};
use crate::version::{self, Tag};
use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

pub struct Options {
    /// The root of the index.
    pub root: PathBuf,
    /// The GitHub org, also the WIT namespace and the ghcr.io namespace, e.g. `componentized`.
    pub org: String,
    pub github_token: Option<String>,
    /// Packages to scan in addition to the discovered ones, e.g. `logging/levels`.
    pub packages: Vec<String>,
    /// Only scan packages that start with one of these, e.g. `logging`.
    pub only: Vec<String>,
    /// Only scan this version of the packages, e.g. `0.3.1`.
    pub version: Option<String>,
    /// The registry of each WIT namespace, from the wkg config.
    pub registries: Config,
    /// Corrections to the source repositories packages' images name.
    pub sources: crate::config::Sources,
    /// The WIT packages indexed in full, each of their releases, e.g. `wasi:http`.
    pub tracked: crate::config::Tracked,
}

const REGISTRY: &str = "ghcr.io";

pub fn run(options: &Options) -> Result<()> {
    let client = http::client()?;
    let oci = Oci::new(client.clone());
    let github = GitHub::new(client.clone(), options.github_token.clone());
    // signatures are checked with cosign, the first time an image is seen; without it, they're
    // left for a scan that has it
    let cosign = crate::signature::available();
    if !cosign {
        eprintln!("note: cosign isn't installed, so no signatures are checked");
    }
    let mut scanner = Scanner {
        options,
        oci,
        cosign,
        client,
        locations: HashMap::new(),
        added: Vec::new(),
        failed: Vec::new(),
    };

    let mut packages = discover(
        &github,
        &options.org,
        &options.only,
        options.version.as_deref(),
    )?;
    packages.extend(options.packages.iter().cloned());
    packages.retain(|package| {
        options.only.is_empty()
            || options
                .only
                .iter()
                .any(|only| package == only || package.starts_with(&format!("{only}/")))
    });
    eprintln!(
        "scanning {} packages under {REGISTRY}/{}{}",
        packages.len(),
        options.org,
        match &options.version {
            Some(version) => format!(", only {version}"),
            None => String::new(),
        }
    );
    for package in &packages {
        if let Err(err) = scanner.scan_package(package) {
            scanner.fail(format!("{}/{package}", options.org), err);
        }
    }
    // a partial scan, e.g. of a repository that just published, leaves them to the next full scan
    if options.only.is_empty() {
        for package in &options.tracked.packages {
            if let Err(err) = scanner.track(package) {
                scanner.fail(package.clone(), err);
            }
        }
    }
    scanner.dependencies()?;
    // a partial scan, e.g. of a repository that just published, leaves them to the next full scan
    if options.only.is_empty() {
        scanner.backfill_components()?;
        scanner.backfill_signatures()?;
        scanner.backfill_sboms()?;
    }
    let removed = remove_superseded(&options.root)?;
    trim_nested(&options.root)?;
    refresh_items(&options.root)?;
    if let Err(err) = refresh_releases(&options.root, &github, &options.sources) {
        scanner.fail("the GitHub releases".to_string(), err);
    }

    eprintln!("indexed {} new versions", scanner.added.len());
    for added in &scanner.added {
        println!("{added}");
    }
    for removed in &removed {
        println!("removed {removed}");
    }
    for (what, err) in &scanner.failed {
        println!("::warning::{what}: {err:#}");
    }
    Ok(())
}

/// Links each stable version to the GitHub release of its source repository tagged with the
/// version, `v0.3.1` or else `0.3.1`. A repository's releases are listed once, and only while one
/// of its stable versions has no release recorded: a release can be published after its packages
/// are indexed. Dev versions have no releases. A repository that isn't on GitHub, or whose releases
/// can't be listed, e.g. without a token past the rate limit, is skipped.
///
/// A version that records the commit it was built from is linked only when the release's tag is
/// that commit: a repository can tag versions of something else, e.g. `wasmCloud/wasmCloud` tags
/// its host's versions, not those of the `wasmcloud:keyvalue` package it publishes.
fn refresh_releases(
    root: &std::path::Path,
    github: &GitHub,
    sources: &crate::config::Sources,
) -> Result<()> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        html_url: String,
        #[serde(default)]
        draft: bool,
    }
    #[derive(Deserialize)]
    struct Commit {
        sha: String,
    }

    // the source a correction names is where the releases are
    let mut stored = data::load(root)?;
    sources.apply(&mut stored);
    // the versions still without a release, by the repository they're built from
    let mut pending: std::collections::BTreeMap<String, Vec<&data::Stored>> = Default::default();
    for stored in &stored {
        let meta = &stored.metadata;
        if meta.release.is_some() || version::stable(&meta.version).is_none() {
            continue;
        }
        let Some(repo) = meta.annotation("source").and_then(github_repo) else {
            continue;
        };
        pending.entry(repo).or_default().push(stored);
    }
    let mut linked = 0;
    for (repo, versions) in pending {
        let Some(releases) = github.list::<Release>(&format!("/repos/{repo}/releases"))? else {
            continue;
        };
        let tags: HashMap<&str, &str> = releases
            .iter()
            .filter(|release| !release.draft)
            .map(|release| (release.tag_name.as_str(), release.html_url.as_str()))
            .collect();
        for stored in versions {
            let version = &stored.metadata.version;
            let tagged = format!("v{version}");
            let Some((tag, url)) = [tagged.as_str(), version.as_str()]
                .into_iter()
                .find_map(|tag| tags.get(tag).map(|url| (tag, *url)))
            else {
                continue;
            };
            if let Some(revision) = stored.metadata.annotation("revision") {
                let revision = revision.trim_end_matches("+dirty");
                let commit = github.get::<Commit>(&format!("/repos/{repo}/commits/{tag}"))?;
                if !commit.is_some_and(|commit| commit.sha.starts_with(revision)) {
                    continue;
                }
            }
            let mut metadata = stored.metadata.clone();
            metadata.release = Some(url.to_string());
            data::write(root, &metadata, &stored.wit)?;
            linked += 1;
        }
    }
    if linked > 0 {
        eprintln!("linked {linked} indexed versions to their GitHub releases");
    }
    Ok(())
}

/// The `owner/repo` of a source repository on GitHub, e.g. `componentized/logging` for
/// `https://github.com/componentized/logging.git`.
fn github_repo(source: &str) -> Option<String> {
    let path = source
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .strip_prefix("https://github.com/")?;
    let (owner, repo) = path.split_once('/')?;
    (!owner.is_empty() && !repo.is_empty() && !repo.contains('/'))
        .then(|| format!("{owner}/{repo}"))
}

/// Re-derives the imports and exports of the indexed components from their stored WIT, updating
/// metadata written by an older scan, e.g. before named imports recorded the interface they alias.
fn refresh_items(root: &std::path::Path) -> Result<()> {
    let stored = data::load(root)?;
    let loader = Loader::new(&stored);
    let mut refreshed = 0;
    for (index, stored) in stored.iter().enumerate() {
        if stored.metadata.kind != data::Kind::Component {
            continue;
        }
        let (resolve, pkg) = loader.resolve(index)?;
        let (imports, exports) = decode::component_items(&resolve, pkg)
            .with_context(|| format!("reading {}", stored.dir.display()))?;
        if imports != stored.metadata.imports || exports != stored.metadata.exports {
            let mut metadata = stored.metadata.clone();
            metadata.imports = imports;
            metadata.exports = exports;
            data::write(root, &metadata, &stored.wit)?;
            refreshed += 1;
        }
    }
    if refreshed > 0 {
        eprintln!("refreshed the imports and exports of {refreshed} indexed versions");
    }
    Ok(())
}

/// Removes each dev version of the index whose release is indexed, e.g. `0.3.1-dev` once `0.3.1`
/// is, as the dev tag that published it moved on to build the release. One that a version staying
/// in the index depends on, e.g. another repository's dev build built against it, stays, so that
/// version still resolves, until it no longer depends on it. Returns those removed, e.g.
/// `componentized:logging@0.3.1-dev`.
fn remove_superseded(root: &std::path::Path) -> Result<Vec<String>> {
    let stored = data::load(root)?;
    let id = |s: &data::Stored| format!("{}@{}", s.metadata.package, s.metadata.version);
    let indexed: BTreeSet<String> = stored.iter().map(id).collect();
    let mut superseded: BTreeSet<String> = stored
        .iter()
        .filter(|s| {
            version::release_of(&s.metadata.version).is_some_and(|release| {
                indexed.contains(&format!("{}@{release}", s.metadata.package))
            })
        })
        .map(id)
        .collect();
    // a superseded version a staying one depends on stays too, and so on, until none does
    loop {
        let needed: BTreeSet<String> = stored
            .iter()
            .filter(|s| !superseded.contains(&id(s)))
            .flat_map(|s| &s.metadata.dependencies)
            .map(|d| d.id())
            .filter(|d| superseded.contains(d))
            .collect();
        if needed.is_empty() {
            break;
        }
        for kept in &needed {
            eprintln!("note: {kept} stays, though its release is indexed, a version depends on it");
        }
        superseded.retain(|s| !needed.contains(s));
    }
    for s in stored.iter().filter(|s| superseded.contains(&id(s))) {
        std::fs::remove_dir_all(&s.dir).with_context(|| format!("removing {}", s.dir.display()))?;
    }
    if !superseded.is_empty() {
        eprintln!(
            "removed {} dev versions superseded by their release",
            superseded.len()
        );
    }
    Ok(superseded.into_iter().collect())
}

/// Reduces the stored WIT of each version to its main package. A decoded component or package
/// nests the parts of the foreign packages it uses, the index holds those packages in full, with
/// their docs. A version keeps its nested packages while a package it depends on is not indexed,
/// so it still resolves on its own.
fn trim_nested(root: &std::path::Path) -> Result<()> {
    let stored = data::load(root)?;
    let loader = Loader::new(&stored);
    let mut trimmed = Vec::new();
    for (index, stored) in stored.iter().enumerate() {
        if !resolve::has_nested(&stored.wit) {
            continue;
        }
        if !loader.dependencies_indexed(index) {
            eprintln!(
                "note: {} keeps its nested packages, a dependency is not indexed",
                stored
                    .dir
                    .strip_prefix(root)
                    .unwrap_or(&stored.dir)
                    .display()
            );
            continue;
        }
        let main = resolve::main_only(&stored.wit)
            .with_context(|| format!("trimming {}", stored.dir.display()))?;
        data::write(root, &stored.metadata, &main)?;
        trimmed.push((
            stored.metadata.package.clone(),
            stored.metadata.version.clone(),
            stored.wit.clone(),
        ));
    }
    // restore the versions that do not resolve from the index, e.g. a dependency itself depends
    // on a package that is not indexed
    loop {
        let stored = data::load(root)?;
        let loader = Loader::new(&stored);
        let mut restored = 0;
        trimmed.retain(|(package, version, wit)| {
            let Some(index) = stored
                .iter()
                .position(|s| s.metadata.package == *package && s.metadata.version == *version)
            else {
                return false;
            };
            match loader.resolve(index) {
                Ok(_) => true,
                Err(err) => {
                    eprintln!("note: {package}@{version} keeps its nested packages: {err:#}");
                    let _ = data::write(root, &stored[index].metadata, wit);
                    restored += 1;
                    false
                }
            }
        });
        if restored == 0 {
            break;
        }
    }
    if !trimmed.is_empty() {
        eprintln!(
            "reduced the WIT of {} indexed versions to their main package",
            trimmed.len()
        );
    }
    Ok(())
}

/// Lists the container packages of the org: a package for each of its public repositories, and one
/// for each of their `components/*` directories. The GitHub Packages API would list them directly,
/// but it only accepts a personal access token (classic), not a workflow's or an app's token.
/// Given `only`, just those repositories are looked up, rather than listing every repository of the
/// org, e.g. for a scan a repository requests once it publishes.
///
/// A repository's components are those of its default branch, and those of each of its release
/// tags, e.g. `v0.2.1`, as a component renamed or removed since keeps the releases it published,
/// e.g. `filesystem/readonly`, which became `filesystem/latch-readonly`. Given `version`, only its
/// tag is, if it has one: a dev build is published from the default branch.
fn discover(
    github: &GitHub,
    org: &str,
    only: &[String],
    version: Option<&str>,
) -> Result<BTreeSet<String>> {
    #[derive(Deserialize)]
    struct Repo {
        name: String,
        #[serde(default)]
        archived: bool,
        #[serde(default)]
        fork: bool,
        #[serde(default)]
        private: bool,
    }
    #[derive(Deserialize)]
    struct GitTag {
        name: String,
    }
    #[derive(Deserialize)]
    struct Content {
        name: String,
        #[serde(rename = "type")]
        kind: String,
    }

    let mut found = BTreeSet::new();
    let repos = if only.is_empty() {
        github
            .list::<Repo>(&format!("/orgs/{org}/repos?type=public"))?
            .ok_or_else(|| anyhow!("listing the repositories of {org}"))?
    } else {
        let mut repos = Vec::new();
        for name in only {
            // `--only` names a repository, its packages are those it publishes, e.g. `logging`
            let name = name.split('/').next().unwrap_or(name);
            match github.get::<Repo>(&format!("/repos/{org}/{name}"))? {
                Some(repo) => repos.push(repo),
                None => eprintln!("warning: {org}/{name} is not a repository"),
            }
        }
        repos
    };
    for repo in repos
        .iter()
        .filter(|r| !r.archived && !r.fork && !r.private)
    {
        found.insert(repo.name.clone());
        // the default branch, then each release tag, by its version, `v0.2.1` or else `0.2.1`
        let tags = github
            .list::<GitTag>(&format!("/repos/{org}/{}/tags", repo.name))?
            .unwrap_or_default();
        let refs = std::iter::once(None).chain(
            tags.into_iter()
                .filter(|tag| {
                    let tagged = version::stable(tag.name.strip_prefix('v').unwrap_or(&tag.name));
                    tagged.is_some_and(|tagged| version.is_none_or(|v| tagged.to_string() == v))
                })
                .map(|tag| Some(tag.name)),
        );
        for at in refs {
            let query = at.map(|tag| format!("?ref={tag}")).unwrap_or_default();
            let contents = github.list::<Content>(&format!(
                "/repos/{org}/{}/contents/components{query}",
                repo.name
            ))?;
            for content in contents.unwrap_or_default() {
                let internal = ["dep-", "internal-", "test-"]
                    .iter()
                    .any(|prefix| content.name.starts_with(prefix));
                if content.kind == "dir" && !internal {
                    found.insert(format!("{}/{}", repo.name, content.name));
                }
            }
        }
    }
    Ok(found)
}

struct Scanner<'a> {
    options: &'a Options,
    oci: Oci,
    /// Whether `cosign` can be run, to check signatures.
    cosign: bool,
    client: reqwest::blocking::Client,
    locations: HashMap<String, std::result::Result<OciLocation, String>>,
    added: Vec<String>,
    failed: Vec<(String, anyhow::Error)>,
}

impl Scanner<'_> {
    fn fail(&mut self, what: String, err: anyhow::Error) {
        eprintln!("warning: {what}: {err:#}");
        self.failed.push((what, err));
    }

    /// Checks the signature of an image the scan sees for the first time, `None` when it can't be
    /// checked, e.g. without cosign, so a later scan checks it.
    fn signature(&mut self, oci: &OciRef) -> Option<data::Signature> {
        if !self.cosign {
            return None;
        }
        match crate::signature::check(&self.oci, &oci.registry, &oci.repository, &oci.digest) {
            Ok(signature) => {
                if let data::Signature::Failed { reason } = &signature {
                    eprintln!(
                        "warning: {}: the signature didn't verify: {reason}",
                        oci.pinned()
                    );
                }
                Some(signature)
            }
            Err(err) => {
                self.fail(format!("the signature of {}", oci.pinned()), err);
                None
            }
        }
    }

    /// Checks the CycloneDX attestation of an image the scan sees for the first time, its SBOM,
    /// and gives the SBOM when it verifies. `None` when it can't be checked, e.g. without cosign,
    /// so a later scan checks it.
    fn sbom(&mut self, oci: &OciRef) -> (Option<data::Sbom>, Option<serde_json::Value>) {
        if !self.cosign {
            return (None, None);
        }
        match crate::signature::sbom(&self.oci, &oci.registry, &oci.repository, &oci.digest) {
            Ok((sbom, document)) => {
                if let data::Sbom::Failed { reason } = &sbom {
                    eprintln!(
                        "warning: {}: the SBOM attestation didn't verify: {reason}",
                        oci.pinned()
                    );
                }
                (Some(sbom), document)
            }
            Err(err) => {
                self.fail(format!("the SBOM of {}", oci.pinned()), err);
                (None, None)
            }
        }
    }

    /// Checks the SBOM attestation of each indexed version whose image hasn't been checked for
    /// one, e.g. one indexed before scans checked them, or by a scan without cosign.
    fn backfill_sboms(&mut self) -> Result<()> {
        if !self.cosign {
            return Ok(());
        }
        let stored = data::load(&self.options.root)?;
        let (mut checked, mut found) = (0, 0);
        for stored in stored {
            if stored.metadata.sbom.is_some() {
                continue;
            }
            let (sbom, document) = self.sbom(&stored.metadata.oci);
            let Some(sbom) = sbom else { continue };
            found += usize::from(document.is_some());
            let mut metadata = stored.metadata.clone();
            metadata.sbom = Some(sbom);
            let dir = data::write(&self.options.root, &metadata, &stored.wit)?;
            data::write_sbom(&dir, document.as_ref())?;
            checked += 1;
        }
        if checked > 0 {
            eprintln!("checked {checked} indexed versions for an SBOM, {found} have one");
        }
        Ok(())
    }

    /// Checks the signature of each indexed image that hasn't been checked, a version's or its
    /// debug build's, e.g. one indexed before scans checked them, or by a scan without cosign.
    fn backfill_signatures(&mut self) -> Result<()> {
        if !self.cosign {
            return Ok(());
        }
        let stored = data::load(&self.options.root)?;
        let mut checked = 0;
        for stored in stored {
            let mut metadata = stored.metadata.clone();
            let mut changed = false;
            for image in std::iter::once(&mut metadata.oci).chain(metadata.debug.as_mut()) {
                if image.signature.is_some() {
                    continue;
                }
                if let Some(signature) = self.signature(image) {
                    image.signature = Some(signature);
                    changed = true;
                    checked += 1;
                }
            }
            if changed {
                data::write(&self.options.root, &metadata, &stored.wit)?;
            }
        }
        if checked > 0 {
            eprintln!("checked the signatures of {checked} indexed images");
        }
        Ok(())
    }

    /// Reads what each indexed component that hasn't recorded it was indexed before scans read,
    /// from its wasm layer, fetched again, once for all of it: its nested components, how a
    /// composition's are wired together, and the component model features it requires.
    fn backfill_components(&mut self) -> Result<()> {
        let stored = data::load(&self.options.root)?;
        let mut backfilled = 0;
        for stored in stored {
            let metadata = &stored.metadata;
            let composed = |parts: &[data::Part]| parts.iter().any(|p| p.code);
            let read_parts = match &metadata.parts {
                None => true,
                Some(parts) => composed(parts) && metadata.wiring.is_none(),
            };
            let read_features = metadata.features.is_none() || metadata.wasm_features.is_none();
            if metadata.kind != data::Kind::Component || !(read_parts || read_features) {
                continue;
            }
            let oci = &metadata.oci;
            let read = self
                .oci
                .blob(&oci.registry, &oci.repository, &oci.layer_digest)
                .context("fetching the wasm layer")
                .and_then(|wasm| Ok((decode::composition(&wasm)?, decode::features(&wasm)?)));
            match read {
                Ok(((parts, wiring), (features, wasm_features))) => {
                    let mut metadata = metadata.clone();
                    metadata.parts = Some(parts);
                    metadata.wiring = wiring;
                    metadata.features = Some(features);
                    metadata.wasm_features = Some(wasm_features);
                    data::write(&self.options.root, &metadata, &stored.wit)?;
                    backfilled += 1;
                }
                Err(err) => self.fail(oci.reference(), err),
            }
        }
        if backfilled > 0 {
            eprintln!("read the nested components and features of {backfilled} indexed versions");
        }
        Ok(())
    }

    /// Indexes the new stable releases of a package of the org, e.g. `logging` or `logging/levels`.
    fn scan_package(&mut self, package: &str) -> Result<()> {
        let org = &self.options.org;
        let repository = format!("{org}/{package}");
        let Some(tags) = self.oci.tags(REGISTRY, &repository)? else {
            return Ok(());
        };
        let debug: BTreeSet<_> = tags
            .iter()
            .filter_map(|tag| match version::classify(tag) {
                Tag::Debug(version) => Some(version.to_string()),
                _ => None,
            })
            .collect();
        // a component of a repository is a package of its own, e.g. `componentized:logging-levels`
        let package_id = format!("{org}:{}", package.replace('/', "-"));
        let releases: BTreeSet<_> = tags
            .iter()
            .filter(|tag| matches!(version::classify(tag), Tag::Release(_)))
            .collect();
        for tag in &tags {
            let version = match version::classify(tag) {
                Tag::Release(version) => version.to_string(),
                Tag::Dev(version) => version.to_string(),
                _ => continue,
            };
            if self
                .options
                .version
                .as_ref()
                .is_some_and(|only| *only != version)
            {
                continue;
            }
            let mut refresh = false;
            match version::release_of(&version) {
                // a release is immutable, index it once
                None => {
                    if data::exists(&self.options.root, &package_id, &version) {
                        continue;
                    }
                }
                // a dev tag moves with each build, until its release is published
                Some(release) => {
                    // once its release is published, a dev build is no longer indexed, and the one
                    // indexed is removed, see `remove_superseded`
                    if releases.contains(&release) {
                        continue;
                    }
                    if let Some(stored) = data::read(&self.options.root, &package_id, &version) {
                        let (digest, _) = match self.oci.manifest(REGISTRY, &repository, tag) {
                            Ok(manifest) => manifest,
                            Err(err) => {
                                self.fail(format!("{REGISTRY}/{repository}:{tag}"), err);
                                continue;
                            }
                        };
                        if digest == stored.oci.digest {
                            continue;
                        }
                        refresh = true;
                    }
                }
            }
            let debug_tag = debug.contains(&version).then(|| format!("{version}_debug"));
            let location = OciLocation {
                registry: REGISTRY.to_string(),
                namespace_prefix: String::new(),
            };
            if let Err(err) = self.index(
                &location,
                &repository,
                tag,
                &package_id,
                debug_tag.as_deref(),
                Origin::Release,
                refresh,
            ) {
                self.fail(format!("{REGISTRY}/{repository}:{tag}"), err);
            }
        }
        Ok(())
    }

    /// Indexes the versions the index depends on that are not indexed yet, until every
    /// dependency is indexed or failed. These are often pre-releases, e.g. `wasi:logging@0.1.0-draft`.
    fn dependencies(&mut self) -> Result<()> {
        let mut attempted = BTreeSet::new();
        loop {
            let missing: BTreeSet<_> = data::load(&self.options.root)?
                .into_iter()
                .flat_map(|stored| stored.metadata.dependencies)
                .filter_map(|dep| Some((dep.package.clone(), dep.version.clone()?)))
                .filter(|(package, version)| !data::exists(&self.options.root, package, version))
                .filter(|dep| !attempted.contains(dep))
                .collect();
            if missing.is_empty() {
                return Ok(());
            }
            for (package, version) in missing {
                attempted.insert((package.clone(), version.clone()));
                if let Err(err) = self.dependency(&package, &version) {
                    self.fail(format!("{package}@{version}"), err);
                }
            }
        }
    }

    fn dependency(&mut self, package: &str, version: &str) -> Result<()> {
        let (namespace, name) =
            data::split_id(package).ok_or_else(|| anyhow!("invalid package id"))?;
        let location = self.location(package)?;
        let repository = location.repository(namespace, name);
        self.index(
            &location,
            &repository,
            version,
            package,
            None,
            Origin::Dependency,
            false,
        )
    }

    /// Indexes each release of a tracked package that isn't indexed yet, e.g. every `wasi:http`
    /// 0.2.x and 0.3.x, and its pre-releases of the versions it never released, e.g.
    /// `wasi:config@0.2.0-draft`, but not the release candidates of a version since released.
    fn track(&mut self, package: &str) -> Result<()> {
        let (namespace, name) =
            data::split_id(package).ok_or_else(|| anyhow!("invalid package id {package}"))?;
        let location = self.location(package)?;
        let repository = location.repository(namespace, name);
        let Some(tags) = self.oci.tags(&location.registry, &repository)? else {
            return Ok(());
        };
        let released: BTreeSet<String> = tags
            .iter()
            .filter_map(|tag| version::stable(tag))
            .map(|v| v.to_string())
            .collect();
        for tag in &tags {
            let wanted = version::stable(tag).is_some()
                || version::prerelease(tag).is_some_and(|v| {
                    !released.contains(&format!("{}.{}.{}", v.major, v.minor, v.patch))
                });
            if !wanted || data::exists(&self.options.root, package, tag) {
                continue;
            }
            if let Err(err) = self.index(
                &location,
                &repository,
                tag,
                package,
                None,
                Origin::Tracked,
                false,
            ) {
                self.fail(format!("{package}@{tag}"), err);
            }
        }
        Ok(())
    }

    /// Where a package is published, from the registry the wkg config maps it to.
    fn location(&mut self, package: &str) -> Result<OciLocation> {
        let mapping = self
            .options
            .registries
            .resolve(package)
            .ok_or_else(|| anyhow!("no registry for {package} in the wkg config"))?;
        match mapping {
            Mapping::Custom { registry, metadata } => http::oci_location(metadata)
                .with_context(|| format!("reading the metadata of {registry} in the wkg config")),
            Mapping::Registry(host) => {
                if !self.locations.contains_key(&host) {
                    let location =
                        http::well_known(&self.client, &host).map_err(|err| format!("{err:#}"));
                    self.locations.insert(host.clone(), location);
                }
                self.locations[&host].clone().map_err(|err| anyhow!(err))
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn index(
        &mut self,
        location: &OciLocation,
        repository: &str,
        tag: &str,
        package_id: &str,
        debug_tag: Option<&str>,
        origin: Origin,
        // replace an indexed version, e.g. a dev build that was rebuilt
        refresh: bool,
    ) -> Result<()> {
        let registry = &location.registry;
        let (mut oci, manifest) = self.fetch(registry, repository, tag)?;
        let wasm = self
            .oci
            .blob(registry, repository, &oci.layer_digest)
            .context("fetching the wasm layer")?;
        let decoded = decode::decode(&wasm)?;

        let mut package = package_id.to_string();
        let mut version = tag.to_string();
        if let Some((name, decoded_version)) = &decoded.package {
            if *name != package {
                eprintln!("note: {registry}/{repository}:{tag} is the WIT package {name}");
                package = name.clone();
            }
            if let Some(decoded_version) = decoded_version
                && *decoded_version != version
            {
                eprintln!(
                    "note: {registry}/{repository}:{tag} is version {decoded_version} of {name}"
                );
                version = decoded_version.clone();
            }
        }
        if !refresh && data::exists(&self.options.root, &package, &version) {
            return Ok(());
        }

        let created = match &manifest.config {
            Some(config) if config.size < 64 * 1024 => self
                .oci
                .blob(registry, repository, &config.digest)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<http::WasmConfig>(&bytes).ok())
                .and_then(|config| config.created),
            _ => None,
        };
        // a new image, or a dev build's new build: its signature is checked once, now, and its
        // debug build's, an image of its own
        oci.signature = self.signature(&oci);
        // and its SBOM, attested of the image, the version's own rather than its debug build's
        let (sbom, sbom_document) = self.sbom(&oci);
        let debug = match debug_tag {
            Some(debug_tag) => match self.fetch(registry, repository, debug_tag) {
                Ok((mut debug, _)) => {
                    debug.signature = self.signature(&debug);
                    Some(debug)
                }
                Err(err) => {
                    eprintln!("warning: {registry}/{repository}:{debug_tag}: {err:#}");
                    None
                }
            },
            None => None,
        };

        let (parts, wiring, features, wasm_features) = match decoded.kind {
            data::Kind::Component => {
                let (parts, wiring) = decode::composition(&wasm)?;
                let (features, wasm_features) = decode::features(&wasm)?;
                (Some(parts), wiring, Some(features), Some(wasm_features))
            }
            data::Kind::Interface => (None, None, None, None),
        };
        let metadata = Metadata {
            package,
            version,
            kind: decoded.kind,
            origin,
            oci,
            debug,
            created,
            annotations: manifest.annotations,
            imports: decoded.imports,
            exports: decoded.exports,
            dependencies: decoded.dependencies,
            release: None,
            parts,
            wiring,
            features,
            wasm_features,
            sbom,
            indexed_at: jiff::Timestamp::now()
                .strftime("%Y-%m-%dT%H:%M:%SZ")
                .to_string(),
        };
        let dir = data::write(&self.options.root, &metadata, &decoded.wit)?;
        data::write_sbom(&dir, sbom_document.as_ref())?;
        let dir = dir.strip_prefix(&self.options.root).unwrap_or(&dir);
        eprintln!("indexed {registry}/{repository}:{tag} -> {}", dir.display());
        self.added
            .push(format!("{}@{}", metadata.package, metadata.version));
        Ok(())
    }

    fn fetch(
        &self,
        registry: &str,
        repository: &str,
        tag: &str,
    ) -> Result<(OciRef, http::Manifest)> {
        let (digest, manifest) = self.oci.manifest(registry, repository, tag)?;
        if manifest
            .media_type
            .as_deref()
            .is_some_and(|media_type| media_type.contains("index"))
        {
            anyhow::bail!("an image index, not a wasm artifact");
        }
        let layer = manifest
            .layers
            .iter()
            .find(|layer| layer.media_type == "application/wasm")
            .or_else(|| manifest.layers.first())
            .ok_or_else(|| anyhow!("the manifest has no layers"))?
            .clone();
        Ok((
            OciRef {
                registry: registry.to_string(),
                repository: repository.to_string(),
                tag: tag.to_string(),
                digest,
                layer_digest: layer.digest,
                size: layer.size,
                signature: None,
            },
            manifest,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_github_repository_of_a_source() {
        for source in [
            "https://github.com/componentized/logging",
            "https://github.com/componentized/logging.git",
            "https://github.com/componentized/logging/",
        ] {
            assert_eq!(
                github_repo(source).as_deref(),
                Some("componentized/logging"),
                "{source}"
            );
        }
        assert_eq!(
            github_repo("https://gitlab.com/componentized/logging"),
            None
        );
        assert_eq!(github_repo("https://github.com/componentized"), None);
        assert_eq!(
            github_repo("https://github.com/componentized/logging/tree/main"),
            None
        );
    }

    #[test]
    fn removes_dev_versions_superseded_by_their_release() {
        let root =
            std::env::temp_dir().join(format!("directory-superseded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |package: &str, version: &str, depends_on: &[(&str, &str)]| {
            let metadata: Metadata = serde_json::from_value(serde_json::json!({
                "package": package,
                "version": version,
                "kind": "interface",
                "origin": "release",
                "oci": {
                    "registry": "ghcr.io",
                    "repository": package.replace(':', "/"),
                    "tag": version,
                    "digest": format!("sha256:{}", "0".repeat(64)),
                    "layer_digest": format!("sha256:{}", "1".repeat(64)),
                    "size": 0,
                },
                "dependencies": depends_on
                    .iter()
                    .map(|(p, v)| serde_json::json!({ "package": p, "version": v }))
                    .collect::<Vec<_>>(),
                "indexed_at": "2026-11-11T00:00:00Z",
            }))
            .unwrap();
            data::write(&root, &metadata, &format!("package {package}@{version};")).unwrap();
        };
        // released, so its dev build goes
        write("a:logging", "0.1.0", &[]);
        write("a:logging", "0.1.0-dev", &[]);
        // released, but a dev build of another package still depends on its dev build
        write("a:config", "0.2.0", &[]);
        write("a:config", "0.2.0-dev", &[]);
        write("b:app", "0.3.0-dev", &[("a:config", "0.2.0-dev")]);
        // not released yet
        write("a:logging", "0.2.0-dev", &[]);

        let removed = remove_superseded(&root).unwrap();
        assert_eq!(removed, ["a:logging@0.1.0-dev"]);
        assert!(!data::exists(&root, "a:logging", "0.1.0-dev"));
        for (package, version) in [
            ("a:logging", "0.1.0"),
            ("a:logging", "0.2.0-dev"),
            ("a:config", "0.2.0-dev"),
            ("b:app", "0.3.0-dev"),
        ] {
            assert!(data::exists(&root, package, version), "{package}@{version}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
