//! The features a component can require, as the index records them: those of the component model
//! (see [`crate::decode::FEATURES`]), with what its explainer says of each, and those of core
//! WebAssembly (see [`crate::decode::CORE_FEATURES`]), with the standard each is part of. Each
//! with how Wasmtime supports it: the `-W` flag that enables it, the first release whose
//! `wasmtime` CLI has the flag, and the release it's on by default from, if it is.
//!
//! The releases are read from Wasmtime's source at each release's tag: `crates/cli-flags` for the
//! flag, the CLI's default Cargo features for whether the released CLI is built with it, and
//! `Config::features` for its default. Releases from [`EARLIEST`] to [`latest`] are checked. Kept by
//! hand, as Wasmtime releases each month: CONTRIBUTING.md says how to check a new one.

/// The component model's explainer, which marks each feature added since its first release with
/// an emoji, e.g. 🔀, and lists them.
pub const EXPLAINER: &str =
    "https://github.com/WebAssembly/component-model/blob/main/design/mvp/Text.md#gated-features";

/// The WebAssembly proposals, each with its status, the standard it's part of once it is.
pub const PROPOSALS: &str = "https://github.com/WebAssembly/proposals";

/// The first Wasmtime release tracked: a feature it supports, or has on by default, is said to
/// be supported, or on, in every release, as [`ALWAYS`].
pub const EARLIEST: u32 = 25;

/// The last Wasmtime release checked, the major version of `wasmtime-cli` pinned in
/// `.config/wasmtime/Cargo.toml`, which Dependabot bumps for each new release: what a later one
/// changed isn't known until it's checked, as CONTRIBUTING.md says.
pub fn latest() -> u32 {
    static LATEST: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
        pinned(include_str!("../.config/wasmtime/Cargo.toml"))
            .expect("`.config/wasmtime/Cargo.toml` pins a major version of `wasmtime-cli`")
    });
    *LATEST
}

/// The major version of `wasmtime-cli` a manifest depends on, e.g. 51 for `"51"` or `"^51.0.0"`.
fn pinned(manifest: &str) -> Option<u32> {
    let manifest: toml::Table = toml::from_str(manifest).ok()?;
    let requirement = manifest
        .get("dependencies")?
        .get("wasmtime-cli")?
        .as_str()?;
    requirement
        .trim_start_matches(['^', '=', '~'])
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// A release for a feature supported, or on by default, from [`EARLIEST`] on, or before it.
pub const ALWAYS: u32 = 0;

/// A feature a component can require.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Feature {
    /// Its name in the index, e.g. `async` or `simd`.
    pub name: &'static str,
    /// The emoji the component model's explainer marks it with, e.g. 🔀, or empty for a core one.
    pub emoji: &'static str,
    /// What it is, e.g. native concurrency support.
    pub summary: &'static str,
    pub status: Status,
    pub wasmtime: Option<Wasmtime>,
}

impl Feature {
    /// Whether it's standard, and always on in Wasmtime, whatever the release, e.g.
    /// `bulk-memory`: a core feature any runtime is expected to support.
    pub fn baseline(&self) -> bool {
        matches!(self.status, Status::Standard(_))
            && self
                .wasmtime
                .is_some_and(|w| w.since == ALWAYS && w.default_since == Some(ALWAYS))
    }
}

/// How settled a feature is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// A component model feature shipped in a WASI release, so no longer open to breaking changes.
    Shipped,
    /// A component model feature not yet shipped in a WASI release.
    Experimental,
    /// A core feature part of a WebAssembly standard, e.g. `2.0`.
    Standard(&'static str),
    /// A core feature still a proposal.
    Proposal,
}

impl Status {
    /// Its badge, e.g. `shipped` or `wasm 2.0`.
    pub fn label(self) -> String {
        match self {
            Status::Shipped => "shipped".to_string(),
            Status::Experimental => "experimental".to_string(),
            Status::Standard(version) => format!("wasm {version}"),
            Status::Proposal => "proposal".to_string(),
        }
    }

    /// What its badge says, on hover.
    pub fn title(self) -> String {
        match self {
            Status::Shipped => {
                "Shipped in a WASI release, so it's no longer open to breaking changes".to_string()
            }
            Status::Experimental => {
                "Not yet shipped in a WASI release, so it may still change".to_string()
            }
            Status::Standard(version) => format!("Part of the WebAssembly {version} standard"),
            Status::Proposal => {
                "A WebAssembly proposal, not yet part of a standard, so it may still change"
                    .to_string()
            }
        }
    }

    /// Whether it's settled: shipped, or standard.
    pub fn settled(self) -> bool {
        matches!(self, Status::Shipped | Status::Standard(_))
    }
}

/// How Wasmtime supports a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wasmtime {
    /// The `-W` option that enables it, e.g. `component-model-async`, or `None` for one that's
    /// always on.
    pub flag: Option<&'static str>,
    /// The first release that supports it, whose `wasmtime` CLI has the flag, or [`ALWAYS`].
    pub since: u32,
    /// The release it's on by default from, without the flag, or [`ALWAYS`].
    pub default_since: Option<u32>,
    /// The flag's earlier name, and the last release that has it, e.g.
    /// `component-model-async-builtins` until 44.
    pub earlier: Option<(&'static str, u32)>,
}

/// Supported from `since`, with the flag.
const fn flag(flag: &'static str, since: u32) -> Option<Wasmtime> {
    Some(Wasmtime {
        flag: Some(flag),
        since,
        default_since: None,
        earlier: None,
    })
}

/// Supported from `since` with the flag, and on by default from `default_since`.
const fn default(flag: &'static str, since: u32, default_since: u32) -> Option<Wasmtime> {
    Some(Wasmtime {
        flag: Some(flag),
        since,
        default_since: Some(default_since),
        earlier: None,
    })
}

/// Always on, without a flag to turn it off.
const ON: Option<Wasmtime> = Some(Wasmtime {
    flag: None,
    since: ALWAYS,
    default_since: Some(ALWAYS),
    earlier: None,
});

const fn component(
    name: &'static str,
    emoji: &'static str,
    summary: &'static str,
    shipped: bool,
    wasmtime: Option<Wasmtime>,
) -> Feature {
    Feature {
        name,
        emoji,
        summary,
        status: if shipped {
            Status::Shipped
        } else {
            Status::Experimental
        },
        wasmtime,
    }
}

const fn core(
    name: &'static str,
    summary: &'static str,
    status: Status,
    wasmtime: Option<Wasmtime>,
) -> Feature {
    Feature {
        name,
        emoji: "",
        summary,
        status,
        wasmtime,
    }
}

/// The component model's features, in the order [`crate::decode::FEATURES`] lists them.
pub const COMPONENT: &[Feature] = &[
    // the flag is in 30, but the released CLI is built with it from 39
    component(
        "async",
        "🔀",
        "native concurrency support, with async functions, streams and futures",
        true,
        default("component-model-async", 39, 46),
    ),
    component(
        "async-stackful",
        "🚟",
        "async lifts without a callback, stackful",
        false,
        flag("component-model-async-stackful", 39),
    ),
    component(
        "more-async-builtins",
        "🚝",
        "more canonical ABI options on more async built-ins",
        false,
        Some(Wasmtime {
            flag: Some("component-model-more-async-builtins"),
            since: 39,
            default_since: None,
            earlier: Some(("component-model-async-builtins", 44)),
        }),
    ),
    component(
        "error-context",
        "📝",
        "the error-context type",
        false,
        flag("component-model-error-context", 34),
    ),
    component(
        "forward",
        "➡️",
        "the stream.forward and future.forward built-ins",
        false,
        None,
    ),
    component(
        "threading",
        "🧵",
        "threading built-ins",
        false,
        flag("component-model-threading", 39),
    ),
    component(
        "gc",
        "🛸",
        "Wasm GC in the canonical ABI",
        false,
        flag("component-model-gc", 35),
    ),
    component(
        "64",
        "🐘",
        "64-bit memories in the canonical ABI, memory64",
        false,
        flag("component-model-memory64", 48),
    ),
    component(
        "fixed-length-lists",
        "🔧",
        "fixed-length lists",
        false,
        flag("component-model-fixed-length-lists", 42),
    ),
    component(
        "map",
        "🗺️",
        "the map type",
        true,
        default("component-model-map", 44, 52),
    ),
    component(
        "values",
        "🪙",
        "value imports and exports, and a component-level start function",
        false,
        None,
    ),
    component(
        "nested-names",
        "🪺",
        "nested namespaces and packages in import and export names",
        false,
        None,
    ),
    component(
        "implements",
        "🏷️",
        "implements and external-id annotations on imports and exports",
        true,
        flag("component-model-implements", 46),
    ),
    component(
        "canon-names",
        "🔗",
        "canonical interface names",
        false,
        flag("component-model-canonical-names", 50),
    ),
    component(
        "accessors",
        "📡",
        "getters and setters",
        false,
        flag("component-model-accessors", 50),
    ),
];

/// Core WebAssembly's features, in the order [`crate::decode::CORE_FEATURES`] lists them.
pub const CORE: &[Feature] = &[
    core(
        "mutable-global",
        "importing and exporting mutable globals",
        Status::Standard("1.0"),
        ON,
    ),
    core(
        "saturating-float-to-int",
        "non-trapping float-to-int conversions",
        Status::Standard("2.0"),
        ON,
    ),
    core(
        "sign-extension",
        "sign-extension operators",
        Status::Standard("2.0"),
        ON,
    ),
    core(
        "multi-value",
        "functions and blocks with more than one result",
        Status::Standard("2.0"),
        default("multi-value", ALWAYS, ALWAYS),
    ),
    core(
        "bulk-memory",
        "bulk memory operations, e.g. memory.copy",
        Status::Standard("2.0"),
        default("bulk-memory", ALWAYS, ALWAYS),
    ),
    core(
        "reference-types",
        "reference types, and more than one table",
        Status::Standard("2.0"),
        default("reference-types", ALWAYS, ALWAYS),
    ),
    core(
        "simd",
        "128-bit SIMD",
        Status::Standard("2.0"),
        default("simd", ALWAYS, ALWAYS),
    ),
    core(
        "relaxed-simd",
        "relaxed SIMD, whose results can differ by platform",
        Status::Standard("3.0"),
        default("relaxed-simd", ALWAYS, ALWAYS),
    ),
    core(
        "tail-call",
        "tail calls",
        Status::Standard("3.0"),
        default("tail-call", ALWAYS, ALWAYS),
    ),
    // on by default before its flag, in 29
    core(
        "extended-const",
        "extended constant expressions",
        Status::Standard("3.0"),
        default("extended-const", ALWAYS, ALWAYS),
    ),
    core(
        "multi-memory",
        "more than one memory",
        Status::Standard("3.0"),
        default("multi-memory", ALWAYS, ALWAYS),
    ),
    core(
        "memory64",
        "64-bit memories",
        Status::Standard("3.0"),
        default("memory64", ALWAYS, 30),
    ),
    core(
        "function-references",
        "typed function references",
        Status::Standard("3.0"),
        default("function-references", ALWAYS, 47),
    ),
    core(
        "gc",
        "garbage collection",
        Status::Standard("3.0"),
        default("gc", ALWAYS, 47),
    ),
    core(
        "exceptions",
        "exception handling",
        Status::Standard("3.0"),
        default("exceptions", 33, 47),
    ),
    // its flag, `legacy-exceptions`, was in 33 to 36, and is again from 52, for Wasmtime's own
    // spec tests, which says it may remove it at any time
    core(
        "legacy-exceptions",
        "the legacy exception-handling instructions, which exceptions replaced",
        Status::Proposal,
        flag("legacy-exceptions", 52),
    ),
    // on by default, the released CLI built with it
    core(
        "threads",
        "shared memories and atomics",
        Status::Proposal,
        default("threads", ALWAYS, ALWAYS),
    ),
    core(
        "shared-everything-threads",
        "shared-everything threads",
        Status::Proposal,
        // its flag, `shared-everything-threads`, was in 33 to 51, and Wasmtime no longer knows
        // of it from 52
        None,
    ),
    core(
        "wide-arithmetic",
        "128-bit arithmetic",
        Status::Proposal,
        default("wide-arithmetic", 27, 49),
    ),
    core(
        "custom-page-sizes",
        "memories with pages smaller than 64 KiB",
        Status::Proposal,
        flag("custom-page-sizes", ALWAYS),
    ),
    core(
        "compact-imports",
        "a compact encoding of the import section",
        Status::Proposal,
        flag("compact-imports", 50),
    ),
    core(
        "stack-switching",
        "stack switching",
        Status::Proposal,
        flag("stack-switching", 35),
    ),
    core("memory-control", "memory control", Status::Proposal, None),
    core(
        "custom-descriptors",
        "custom descriptors",
        Status::Proposal,
        None,
    ),
    core(
        "acquire-release-atomics",
        "acquire-release atomics",
        Status::Proposal,
        None,
    ),
    core(
        "multibyte-array-access",
        "multibyte array access",
        Status::Proposal,
        None,
    ),
];

/// A component model feature by its name in the index.
pub fn component_feature(name: &str) -> Option<&'static Feature> {
    COMPONENT.iter().find(|f| f.name == name)
}

/// A core feature by its name in the index.
pub fn core_feature(name: &str) -> Option<&'static Feature> {
    CORE.iter().find(|f| f.name == name)
}

/// The Wasmtime releases that support every one of `features`: the first with flags, the latest
/// any one of them arrived in, and the first without, the latest any one of them was on by
/// default from, `None` when one never is. Either is [`ALWAYS`] for every release. `None` when
/// Wasmtime doesn't support one of them, or one isn't known.
pub fn wasmtime_releases(features: &[&Feature]) -> Option<(u32, Option<u32>)> {
    let mut with_flags = ALWAYS;
    let mut without_flags = Some(ALWAYS);
    for feature in features {
        let wasmtime = feature.wasmtime?;
        with_flags = with_flags.max(wasmtime.since);
        without_flags = without_flags
            .zip(wasmtime.default_since)
            .map(|(a, b)| a.max(b));
    }
    Some((with_flags, without_flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_through_the_pinned_release() {
        assert_eq!(pinned("[dependencies]\nwasmtime-cli = \"52\"\n"), Some(52));
        assert_eq!(
            pinned("[dependencies]\nwasmtime-cli = \"^52.0.1\"\n"),
            Some(52)
        );
        assert_eq!(pinned("[dependencies]\nwasmtime = \"52\"\n"), None);
        assert!(latest() >= EARLIEST);
    }

    #[test]
    fn describes_each_feature_the_index_records() {
        let names = |features: &[Feature]| features.iter().map(|f| f.name).collect::<Vec<_>>();
        let recorded = |table: &[(&'static str, wasmparser::WasmFeatures)]| {
            table.iter().map(|(n, _)| *n).collect::<Vec<_>>()
        };
        assert_eq!(names(COMPONENT), recorded(crate::decode::FEATURES));
        assert_eq!(names(CORE), recorded(crate::decode::CORE_FEATURES));
    }

    #[test]
    fn the_wasmtime_a_component_needs() {
        let features = |component: &[&str], core: &[&str]| {
            component
                .iter()
                .map(|n| component_feature(n).unwrap())
                .chain(core.iter().map(|n| core_feature(n).unwrap()))
                .collect::<Vec<_>>()
        };
        // async is on by default from 46
        assert_eq!(
            wasmtime_releases(&features(&["async"], &["bulk-memory"])),
            Some((39, Some(46)))
        );
        // map is on by default from 52, implements never is
        assert_eq!(
            wasmtime_releases(&features(&["async", "map"], &[])),
            Some((44, Some(52)))
        );
        assert_eq!(
            wasmtime_releases(&features(&["async", "map", "implements"], &[])),
            Some((46, None))
        );
        // standard features Wasmtime has always had on
        assert_eq!(
            wasmtime_releases(&features(&[], &["sign-extension", "reference-types"])),
            Some((ALWAYS, Some(ALWAYS)))
        );
        assert_eq!(
            wasmtime_releases(&features(&[], &["memory64", "exceptions"])),
            Some((33, Some(47)))
        );
        assert_eq!(
            wasmtime_releases(&features(&[], &[])),
            Some((ALWAYS, Some(ALWAYS)))
        );
        // Wasmtime doesn't support value imports
        assert_eq!(
            wasmtime_releases(&features(&["async", "values"], &[])),
            None
        );
    }
}
