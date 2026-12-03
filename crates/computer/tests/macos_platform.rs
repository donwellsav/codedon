//! The macOS driver contract, runnable on an ordinary GitHub-hosted macOS runner.
//!
//! TCC cannot be granted to a hosted runner (SIP protects `TCC.db`), so this test asserts the
//! *permission-aware* contract instead: the driver reports `platform: "macos"` with the
//! `axscreencapture` driver, its capability flags agree with the actual TCC state, and an operation
//! that needs a grant returns a typed, actionable refusal — never the old
//! `computer_unavailable`-because-unsupported error, and never a fake success.
//!
//! The real-window, grant-required proof is `macos_smoke.rs`, which is `#[ignore]`d and documented as
//! a manual gate in `docs/computer-use-macos.md` §6.

#![cfg(target_os = "macos")]

use codedon_computer::{KeyRequest, SnapshotLimits, TextRequest};

#[test]
fn the_macos_driver_reports_macos_and_its_tcc_state() {
    let driver = codedon_computer::driver();
    let capabilities = driver.capabilities();
    assert_eq!(capabilities.platform, "macos");
    assert_eq!(capabilities.driver, "axscreencapture");
    assert!(
        capabilities.requires_consent,
        "T2 always requires per-call consent"
    );
    assert_eq!(
        capabilities.available,
        codedon_computer::accessibility_trusted(),
        "`available` reflects the Accessibility grant"
    );
    assert_eq!(
        capabilities.tree, capabilities.available,
        "the tree needs Accessibility"
    );
    assert_eq!(
        capabilities.semantic_actions, capabilities.available,
        "T1 needs Accessibility"
    );
    assert_eq!(
        capabilities.raw_input, capabilities.available,
        "T2 needs Accessibility"
    );
    assert_eq!(
        capabilities.waits, capabilities.available,
        "tree waits need Accessibility"
    );
    assert_eq!(
        capabilities.screenshot,
        codedon_computer::screen_recording_allowed(),
        "screenshots reflect the Screen Recording grant"
    );

    // The reason field is the actionable permission hint when a grant is missing, and the driver
    // must never claim it is unavailable because the platform is unimplemented.
    if capabilities.available && capabilities.screenshot {
        assert!(capabilities.reason.is_none(), "{:?}", capabilities.reason);
    } else {
        let reason = capabilities
            .reason
            .as_deref()
            .expect("a missing TCC grant is explained");
        if !capabilities.available {
            assert!(reason.contains("Accessibility"), "{reason}");
            assert!(reason.contains("Privacy_Accessibility"), "{reason}");
        } else {
            assert!(reason.contains("Screen Recording"), "{reason}");
            assert!(reason.contains("Privacy_ScreenCapture"), "{reason}");
        }
    }

    // Observation of the window inventory does not need Accessibility (CoreGraphics lists windows
    // for every process), so it must not be refused as unsupported just because TCC is missing. A
    // hosted runner can also expose no window server at all; that is an environment error, not a
    // permission or platform refusal.
    match driver.list_windows() {
        Ok(windows) => assert!(windows.len() <= 512),
        Err(error) => assert_ne!(
            error.code(),
            "computer_unavailable",
            "the macOS window inventory is implemented: {error}"
        ),
    }
}

#[test]
fn an_operation_that_needs_a_grant_is_a_typed_actionable_refusal() {
    let driver = codedon_computer::driver();
    let capabilities = driver.capabilities();
    // `u32::MAX` is outside the CoreGraphics window-id space this driver lists, so the only possible
    // outcomes are the typed not-found (granted) or the typed permission refusal (ungranted).
    let missing_window = i64::from(u32::MAX);
    let error = driver
        .snapshot(missing_window, SnapshotLimits::default())
        .expect_err("that window does not exist or Accessibility is missing");
    assert_ne!(
        error.code(),
        "computer_unavailable",
        "macOS is implemented; a TCC refusal is not an unsupported platform: {error}"
    );
    if capabilities.available {
        assert_eq!(error.code(), "computer_window_not_found");
    } else {
        assert_eq!(error.code(), "computer_refused");
        assert!(
            error.to_string().contains("Privacy_Accessibility"),
            "{error}"
        );
        assert!(error.to_string().contains("-25211"), "{error}");
    }

    // Consent is checked before the permission state: the wire contract's typed consent refusal must
    // not depend on TCC.
    let consent = driver
        .type_text(&TextRequest {
            window: 1,
            text: "hello".to_string(),
            element: None,
            submit: false,
            consent: false,
        })
        .expect_err("raw input without consent");
    assert_eq!(consent.code(), "computer_consent_required");
    let consent = driver
        .press_keys(&KeyRequest {
            window: 1,
            modifiers: Vec::new(),
            keys: vec!["enter".to_string()],
            consent: false,
        })
        .expect_err("keys without consent");
    assert_eq!(consent.code(), "computer_consent_required");
}
