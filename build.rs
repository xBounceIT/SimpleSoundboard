use std::{env, process::Command};

fn main() {
    // The app version is derived at build time, never bumped by hand:
    // 1. `$SIMPLE_SOUNDBOARD_VERSION` when set (the release workflow passes
    //    the pushed tag through it, so a release always carries its tag
    //    even from a shallow checkout without tag refs);
    // 2. the nearest reachable `vX.Y.Z` git tag (`git describe`);
    // 3. the `Cargo.toml` package version, a placeholder fallback for
    //    source tarballs built outside a git checkout.
    println!("cargo:rerun-if-env-changed=SIMPLE_SOUNDBOARD_VERSION");
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/packed-refs");
    let version = resolve_version();
    println!("cargo:rustc-env=SIMPLE_SOUNDBOARD_APP_VERSION={version}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let _ = embed_resource::compile("app.rc", embed_resource::NONE);
    }
}

fn resolve_version() -> String {
    if let Ok(value) = env::var("SIMPLE_SOUNDBOARD_VERSION")
        && !value.trim().is_empty()
    {
        return normalize(&value).unwrap_or_else(|| {
            panic!("SIMPLE_SOUNDBOARD_VERSION '{value}' is not a valid vX.Y.Z version")
        });
    }
    if let Some(version) = git_tag_version() {
        return version;
    }
    env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string())
}

fn git_tag_version() -> Option<String> {
    let output = Command::new("git")
        .args([
            "describe",
            "--tags",
            "--match",
            "v[0-9]*.[0-9]*.[0-9]*",
            "--abbrev=0",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    normalize(&String::from_utf8_lossy(&output.stdout))
}

/// Strip an optional `v`/`V` prefix and require a numeric `X.Y.Z` core
/// (a `-prerelease`/`+build` suffix is kept, mirroring `parse_version` in
/// `src/update.rs`).
fn normalize(raw: &str) -> Option<String> {
    let version = raw.trim().trim_start_matches(['v', 'V']);
    let core = version.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let patch = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    for part in [major, minor, patch] {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()?;
    }
    Some(version.to_string())
}
