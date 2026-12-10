//! macOS Keychain storage for the master password, so the MCP server and
//! the popup can unlock the vault without the password sitting in a
//! config file or an environment variable.
//!
//! The item is a generic password: service `KeyPop`, account `master`.
//! It lives in the user's login Keychain and is protected by macOS like
//! any other app's saved password. This is opt-in (`keypop keychain
//! enable`) and the password itself is verified against the vault before
//! it is stored.
//!
//! On non-macOS platforms every operation reports unavailability.

pub const SERVICE: &str = "KeyPop";
pub const ACCOUNT: &str = "master";

#[cfg(target_os = "macos")]
fn run_security(args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new("security")
        .args(args)
        .output()
        .map_err(|e| format!("failed to run `security`: {e}"))
}

/// The password stored in the Keychain, if any.
#[cfg(target_os = "macos")]
pub fn stored_password() -> Option<String> {
    let out = run_security(&[
        "find-generic-password",
        "-s",
        SERVICE,
        "-a",
        ACCOUNT,
        "-w",
    ])
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let pw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if pw.is_empty() {
        None
    } else {
        Some(pw)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn stored_password() -> Option<String> {
    None
}

/// Whether a Keychain item exists (never returns the password itself).
pub fn is_enabled() -> bool {
    stored_password().is_some()
}

/// Store (or replace) the master password in the Keychain.
#[cfg(target_os = "macos")]
pub fn store_password(password: &str) -> Result<(), String> {
    let out = run_security(&[
        "add-generic-password",
        "-s",
        SERVICE,
        "-a",
        ACCOUNT,
        "-w",
        password,
        "-U",
    ])?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "security add-generic-password failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(not(target_os = "macos"))]
pub fn store_password(_password: &str) -> Result<(), String> {
    Err("the macOS Keychain is only available on macOS".to_string())
}

/// Remove the Keychain item. Returns true when an item was removed.
#[cfg(target_os = "macos")]
pub fn remove_password() -> Result<bool, String> {
    let out = run_security(&["delete-generic-password", "-s", SERVICE, "-a", ACCOUNT])?;
    Ok(out.status.success())
}

#[cfg(not(target_os = "macos"))]
pub fn remove_password() -> Result<bool, String> {
    Err("the macOS Keychain is only available on macOS".to_string())
}
