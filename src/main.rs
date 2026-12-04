//! The componentized directory: indexes the components and WIT packages published under
//! ghcr.io/componentized and renders them as a static site.

mod advisories;
mod api;
mod config;
mod data;
mod decode;
mod features;
mod http;
mod icons;
mod license;
mod resolve;
mod scan;
mod signature;
mod site;
mod version;
mod wit_html;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// The root of the index, `{namespace}/{name}/{version}/`
    #[arg(long, global = true, default_value = "index")]
    data: PathBuf,
    /// Corrections to the source repositories packages' images name
    #[arg(long, global = true, default_value = ".config/directory/sources.toml")]
    sources: PathBuf,
    /// The WIT packages indexed in full, each of their releases
    #[arg(long, global = true, default_value = ".config/directory/tracked.toml")]
    tracked: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Index the new releases of the org's packages, and the versions they depend on
    Scan {
        /// The GitHub org whose ghcr.io packages are scanned, also their WIT namespace
        #[arg(long, default_value = "componentized")]
        org: String,
        /// A GitHub token, which raises the GitHub API's rate limits for discovery and releases
        #[arg(long, env = "GITHUB_TOKEN", hide_env_values = true)]
        github_token: Option<String>,
        /// A package to scan in addition to the discovered ones, e.g. `logging/levels`
        #[arg(long = "package")]
        packages: Vec<String>,
        /// Only scan the packages of these repositories, e.g. `logging`. The tracked packages wait
        /// for a full scan
        #[arg(long)]
        only: Vec<String>,
        /// Only scan this version of the packages, e.g. `0.3.1` or `0.3.2-dev`, the release a
        /// repository just published. A leading `v` is dropped, e.g. a release's tag `v0.3.1`
        #[arg(long, requires = "only")]
        version: Option<String>,
        /// The wkg config that maps WIT namespaces to registries
        #[arg(long, default_value = ".config/wasm-pkg/config.toml")]
        config: PathBuf,
    },
    /// Check the packages the indexed SBOMs list for known advisories, from OSV.dev, into the
    /// index's `advisories.json`
    Advisories,
    /// Render the index as a static site
    Build {
        /// The output directory
        #[arg(long, default_value = "_site")]
        out: PathBuf,
        /// The URL the site is served from, for canonical links
        #[arg(long, default_value = "https://componentized.dev")]
        base_url: String,
        /// Synthetic packages, laid out like the index, whose pages are rendered but not listed,
        /// counted or linked from the index's pages
        #[arg(long, default_value = "samples")]
        samples: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Scan {
            org,
            github_token,
            packages,
            only,
            version,
            config,
        } => scan::run(&scan::Options {
            root: cli.data,
            org,
            github_token: github_token.filter(|token| !token.is_empty()),
            packages,
            only,
            version: version.map(|version| version.trim_start_matches('v').to_string()),
            registries: config::Config::load(&config)?,
            sources: config::Sources::load(&cli.sources)?,
            tracked: config::Tracked::load(&cli.tracked)?,
        }),
        Command::Advisories => advisories::run(&cli.data),
        Command::Build {
            out,
            base_url,
            samples,
        } => site::build(
            &cli.data,
            &samples,
            &out,
            &base_url,
            &config::Sources::load(&cli.sources)?,
        ),
    }
}
