//! On every platform that is neither Windows nor macOS this build returns a **typed unsupported**
//! for computer use — the UI must render an unavailable state and the MCP tools must report the same
//! reason. macOS has its own driver and its own contract test (`macos_platform.rs`); this test is the
//! Linux (and other-platform) half of the contract. On Windows it compiles to nothing.

#![cfg(not(any(windows, target_os = "macos")))]

use codedon_computer::{DRIVER_ENV, SnapshotLimits};

#[test]
fn the_native_driver_is_a_typed_unsupported_on_this_platform() {
    let driver = codedon_computer::driver();
    let capabilities = driver.capabilities();
    assert!(!capabilities.available);
    assert!(!capabilities.tree);
    assert!(!capabilities.screenshot);
    assert!(!capabilities.semantic_actions);
    assert!(!capabilities.raw_input);
    assert!(
        capabilities.reason.is_some(),
        "the unsupported reason is explicit"
    );
    assert_eq!(capabilities.platform, std::env::consts::OS);

    let error = driver
        .snapshot(1, SnapshotLimits::default())
        .expect_err("unsupported");
    assert_eq!(error.code(), "computer_unavailable");
    assert!(error.to_string().contains("unavailable"), "{error}");
    assert!(
        driver
            .list_windows()
            .expect_err("unsupported")
            .to_string()
            .contains(std::env::consts::OS)
    );
    let _ = DRIVER_ENV;
}
