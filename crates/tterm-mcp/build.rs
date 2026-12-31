//! Resolve the same channel as the desktop even when building the bridge alone.
#[path = "../tterm-core/build_support/identity.rs"]
mod identity;

const APP_CHANNEL_ENV: &str = "TTERM_APP_CHANNEL";

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

fn main() {
    println!("cargo:rerun-if-changed=../tterm-core/build_support/identity.rs");
    println!("cargo:rerun-if-env-changed={APP_CHANNEL_ENV}");
    let (identifier, _) = identity::identity_for(identity::resolve_channel());
    println!("cargo:rustc-env=TTERM_APP_IDENTIFIER={identifier}");
}
