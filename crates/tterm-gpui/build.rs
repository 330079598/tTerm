use std::env;
use std::process;

const APP_VERSION_ENV: &str = "TTERM_APP_VERSION";
const APP_CHANNEL_ENV: &str = "TTERM_APP_CHANNEL";

fn main() {
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-changed=resources/icons/icon.ico");
    println!("cargo:rerun-if-env-changed={APP_VERSION_ENV}");
    println!("cargo:rerun-if-env-changed={APP_CHANNEL_ENV}");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && let Err(error) =
            embed_resource::compile("windows.rc", embed_resource::NONE).manifest_optional()
    {
        fail(&format!(
            "failed to embed the Windows application icon: {error}"
        ));
    }

    let version = resolve_version();
    let channel = resolve_channel();
    let (identifier, name) = identity_for(channel);

    println!("cargo:rustc-env={APP_VERSION_ENV}={version}");
    println!("cargo:rustc-env={APP_CHANNEL_ENV}={channel}");
    println!("cargo:rustc-env=TTERM_APP_IDENTIFIER={identifier}");
    println!("cargo:rustc-env=TTERM_APP_NAME={name}");
}

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    process::exit(1);
}

/// Resolves the application version from the override or the package version.
fn resolve_version() -> String {
    match env::var(APP_VERSION_ENV) {
        Ok(value) if !value.trim().is_empty() => {
            let version = value.trim();
            if !is_semver(version) {
                fail(&format!(
                    "{APP_VERSION_ENV} '{version}' is not a valid SemVer version; \
                     expected MAJOR.MINOR.PATCH with optional -prerelease and +build"
                ));
            }
            version.to_string()
        }
        _ => match env::var("CARGO_PKG_VERSION") {
            Ok(version) if !version.trim().is_empty() => version,
            _ => fail("CARGO_PKG_VERSION is missing or empty"),
        },
    }
}

/// Resolves the channel from the override, defaulting by Cargo profile.
fn resolve_channel() -> &'static str {
    match env::var(APP_CHANNEL_ENV) {
        Ok(value) if !value.trim().is_empty() => match value.trim() {
            "production" => "production",
            "gpui-dev" => "gpui-dev",
            other => fail(&format!(
                "{APP_CHANNEL_ENV} '{other}' is invalid; expected 'production' or 'gpui-dev'"
            )),
        },
        _ => match env::var("PROFILE").as_deref() {
            Ok("release") => "production",
            _ => "gpui-dev",
        },
    }
}

/// Maps a channel to its application identifier and display name.
fn identity_for(channel: &str) -> (&'static str, &'static str) {
    match channel {
        "production" => ("com.stone.tTerm", "tTerm"),
        _ => ("com.stone.tTerm.gpui-dev", "tTerm GPUI Dev"),
    }
}

/// Checks strict MAJOR.MINOR.PATCH with optional prerelease and build metadata.
fn is_semver(value: &str) -> bool {
    if value.is_empty() || value.starts_with('v') || value.chars().any(char::is_whitespace) {
        return false;
    }
    let (without_build, build) = match value.split_once('+') {
        Some((main, build)) => {
            if build.contains('+') {
                return false;
            }
            (main, Some(build))
        }
        None => (value, None),
    };
    if let Some(build) = build
        && !valid_identifiers(build)
    {
        return false;
    }
    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (without_build, None),
    };
    if let Some(prerelease) = prerelease
        && !valid_identifiers(prerelease)
    {
        return false;
    }
    let segments: Vec<&str> = core.split('.').collect();
    if segments.len() != 3 {
        return false;
    }
    segments.iter().all(|segment| is_numeric_segment(segment))
}

fn is_numeric_segment(segment: &str) -> bool {
    if segment.is_empty() || !segment.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    // Strict SemVer forbids leading zeros in numeric core segments.
    segment == "0" || !segment.starts_with('0')
}

fn valid_identifiers(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}
