

# Contributing to Componentized

The Componentized project team welcomes contributions from the community. A contributor license agreement (CLA) is not required. You own full rights to your contribution and agree to license the work to the community under the Apache License v2.0, via a [Developer Certificate of Origin (DCO)](https://developercertificate.org).

## Contribution Flow

This is a rough outline of what a contributor's workflow looks like:

- Create a topic branch from where you want to base your work
- Make commits of logical units
- Make sure your commit messages are in the proper format (see below)
- Push your changes to a topic branch in your fork of the repository
- Submit a pull request

Example:

``` shell
git remote add upstream https://github.com/componentized/directory.git
git checkout -b my-new-feature main
git commit -s -a
git push origin my-new-feature
```

### Staying In Sync With Upstream

When your branch gets out of sync with the upstream/main branch, use the following to update:

``` shell
git checkout my-new-feature
git fetch -a
git pull --rebase upstream main
git push --force-with-lease origin my-new-feature
```

### Updating pull requests

If your PR fails to pass CI or needs changes based on code review, you'll most likely want to squash these changes into
existing commits.

If your pull request contains a single commit or your changes are related to the most recent commit, you can simply
amend the commit.

``` shell
git add .
git commit --amend
git push --force-with-lease origin my-new-feature
```

If you need to squash changes into an earlier commit, you can use:

``` shell
git add .
git commit --fixup <commit>
git rebase -i --autosquash main
git push --force-with-lease origin my-new-feature
```

Be sure to add a comment to the PR indicating your new changes are ready to review, as GitHub does not generate a
notification when you git push.

### Code Style

### Checking a new Wasmtime release

A component's page and the compare pages say which Wasmtime releases support the features it requires: the
component model's, e.g. `async`, and core WebAssembly's, e.g. `simd`. That's from a table kept by hand in
[`src/features.rs`](src/features.rs), checked against each Wasmtime release from `EARLIEST` through the release
[`.config/wasmtime/Cargo.toml`](.config/wasmtime/Cargo.toml) pins, the major version of `wasmtime-cli`, which the pages
say they're checked through.

Wasmtime releases each month. Dependabot watches the pin, and opens a pull request for each new major release, e.g. 52;
minor and patch releases change no features, so it ignores them. The [Wasmtime workflow](.github/workflows/wasmtime.yaml)
then compares the new release with the one before it, and reports what changed in its job's summary:

- **Nothing the table tracks changed**: the check passes. Merge the pull request, and the pages say they're checked
  through 52.
- **Something changed**: the check fails. Update the table in the pull request, as below, and push to its branch, or,
  when nothing in the table needs to change, e.g. a new Cargo feature that gates no flag, add the `wasmtime-checked`
  label. The check then passes.

To compare a release by hand, e.g. 52 with 51:

``` shell
scripts/wasmtime-features.sh 52
```

This reads Wasmtime's source at the release's tag and shows what changed since 51: the `wasmtime` CLI's `-W` options,
each with the Cargo feature that gates it, the Cargo features the released CLI is built with, the features on by
default (`Config::features`), and the features Wasmtime knows of at all.

To update the table for a release, e.g. 52:

1. Update each feature in [`src/features.rs`](src/features.rs) the release changed:

   - **A new `-W` option** for a feature: set its `flag`, and `since` to 52. When a Cargo feature gates the option, the
     released CLI only has it once its default Cargo features include that feature; until then the flag needs a custom
     build, so `since` is the first release that does. Async's flags, e.g., are in 30, but the CLI is built with them
     from 39.
   - **A feature newly on by default**, a change to `Config::features`, e.g. `CM_ASYNC` in 46: set its `default_since`
     to 52. For the core features, mind what a group adds, e.g. `WASM3` in 47.
   - **A renamed option**: set `flag` to the new name, and `earlier` to the old one with 51, the last release that has
     it.
   - **A removed option**, or a feature Wasmtime no longer knows of: set its `wasmtime` to `None`, and say since when
     in a comment, as `shared-everything-threads` does.

2. Run `cargo test`, then build the site and look at a component's Features section and a compare page.

When `wasmparser` is upgraded, it may know of features it didn't. Add each new component model feature to
`decode::FEATURES` and each new core one to `decode::CORE_FEATURES`, and to the table in `src/features.rs` in the same
order: a test checks they agree. A scan only reads the features of a version that hasn't recorded them, so the indexed
versions keep what they have: to read them again, remove `features` and `wasm_features` from their `metadata.json`, and
run a full scan.

The table goes by the flags alone. A component built with newer tools can use a newer encoding of a feature, which only
a later release reads, e.g. a component using `threading` that only Wasmtime 48 reads, while its flag is in 39.

### Formatting Commit Messages

We follow the conventions on [How to Write a Git Commit Message](http://chris.beams.io/posts/git-commit/).

Be sure to include any related GitHub issue references in the commit message.  See
[GFM syntax](https://guides.github.com/features/mastering-markdown/#GitHub-flavored-markdown) for referencing issues
and commits.

## Reporting Bugs and Creating Issues

When opening a new issue, try to roughly follow the commit message format conventions above.
