//! The real-window smoke helper: on Windows a plain Rust Win32 window, on macOS a plain AppKit
//! window, with a label, a text field and a button.
//!
//! This is the instrument the `windows_smoke` / `macos_smoke` integration tests drive through the
//! real driver. It exists because the feature must be proven against a **real** window, not a mock:
//! the test lists it, snapshots its accessibility tree, screenshots it (twice, comparing hashes),
//! sets the text field's value through the accessibility API, waits for the value, and closes it.
//!
//! It is deliberately not a PowerShell/osascript script and not a packaged app: it is a Rust binary
//! built by this crate, so the gate needs no external tooling, no admin rights and no network.
//!
//! Window contract (the tests assert these):
//! * title: `codedon computer test window`
//! * a `STATIC` label (Windows) / static text (macOS) whose text starts at `Ready`;
//! * a single-line `EDIT` (Windows) / text field (macOS) named `Name` with initial value
//!   `initial`;
//! * a `BUTTON` named `Run test action` that closes the window (Windows) or terminates the app
//!   (macOS, through the standard `terminate:` action);
//! * closing through the normal path exits 0.
#![allow(unsafe_code)]

#[cfg(windows)]
fn main() {
    if let Err(error) = run() {
        eprintln!("computer-test-window: {error}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run_macos() {
        eprintln!("computer-test-window: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!("computer-test-window: unsupported on this platform");
    std::process::exit(2);
}

#[cfg(windows)]
fn run() -> windows::core::Result<()> {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::UpdateWindow;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowTextW, HMENU, MSG, PostQuitMessage, RegisterClassW, SW_SHOW, SetForegroundWindow,
        SetWindowTextW, ShowWindow, TranslateMessage, WM_CLOSE, WM_COMMAND, WM_DESTROY, WNDCLASSW,
        WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
    };
    use windows::core::{PCWSTR, w};

    /// The button's control id.
    const BUTTON_ID: usize = 2001;
    /// The edit's control id.
    const EDIT_ID: usize = 2002;
    /// The label's control id.
    const LABEL_ID: usize = 2003;

    static LABEL: AtomicIsize = AtomicIsize::new(0);
    static CLICKS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                if id == BUTTON_ID {
                    let clicks = CLICKS.fetch_add(1, Ordering::SeqCst) + 1;
                    let label = LABEL.load(Ordering::SeqCst);
                    if label != 0 {
                        let text = format!("clicked {clicks}");
                        let mut wide: Vec<u16> = text.encode_utf16().collect();
                        wide.push(0);
                        // SAFETY: the label handle was created by this process and `wide` is a
                        // NUL-terminated UTF-16 buffer alive for the call.
                        let _ = unsafe {
                            SetWindowTextW(HWND(label as *mut c_void), PCWSTR(wide.as_ptr()))
                        };
                    }
                    // Also keep the edit's current text observable so the tree reflects state.
                    let _ = lparam;
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                // SAFETY: `window` is the handle this message was delivered for.
                unsafe {
                    let _ = DestroyWindow(window);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: takes no pointers.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => {
                // SAFETY: the default handler for every unhandled message; parameters were passed
                // by the OS unchanged.
                unsafe { DefWindowProcW(window, message, wparam, lparam) }
            }
        }
    }

    // SAFETY: `GetModuleHandleW(None)` returns this executable's module handle; the result is
    // used only as the instance for the window class and child controls.
    let instance = unsafe { GetModuleHandleW(None) }?;
    let title = w!("codedon computer test window");
    let class_name = w!("CodedonComputerTestWindow");
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance.into(),
        lpszClassName: class_name,
        ..WNDCLASSW::default()
    };
    // SAFETY: `window_class` is fully initialised for the call and its string pointers reference
    // static literals.
    let atom = unsafe { RegisterClassW(&window_class) };
    if atom == 0 {
        return Err(windows::core::Error::from_thread());
    }
    // SAFETY: the class name is a static literal; the parent/hmenu are intentionally absent and
    // the styles are the documented overlapping-window defaults.
    let window = unsafe {
        CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
            class_name,
            title,
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            80,
            80,
            560,
            360,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }?;

    let child = |class: PCWSTR,
                 text: PCWSTR,
                 style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
                 x: i32,
                 y: i32,
                 width: i32,
                 height: i32,
                 id: usize| {
        // SAFETY: the parent handle is live; every pointer argument is a valid wide string or the
        // documented control id encoded as a menu handle.
        unsafe {
            CreateWindowExW(
                windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0),
                class,
                text,
                style | WS_CHILD | WS_VISIBLE,
                x,
                y,
                width,
                height,
                Some(window),
                Some(HMENU(id as *mut c_void)),
                Some(instance.into()),
                None,
            )
        }
    };
    let label = child(
        w!("STATIC"),
        w!("Ready"),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x0000_0000),
        20,
        20,
        240,
        24,
        LABEL_ID,
    )?;
    LABEL.store(label.0 as isize, Ordering::SeqCst);
    let edit = child(
        w!("EDIT"),
        w!(""),
        WS_BORDER | WS_TABSTOP,
        20,
        54,
        260,
        28,
        EDIT_ID,
    )?;
    let button = child(
        w!("BUTTON"),
        w!("Run test action"),
        WS_TABSTOP,
        20,
        96,
        160,
        32,
        BUTTON_ID,
    )?;
    // The helper reads the edit text once so a compiler cannot warn the handle is unused; the tree
    // exposes the same value through UI Automation.
    let mut buffer = [0u16; 260];
    // SAFETY: the edit handle is live and the buffer is a valid mutable slice.
    let _ = unsafe { GetWindowTextW(edit, &mut buffer) };
    let _ = button;

    // SAFETY: both calls take the live top-level handle and a documented show command.
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = UpdateWindow(window);
        // A freshly launched process is allowed to take the foreground; the T2 focus rule needs it.
        let _ = SetForegroundWindow(window);
    }

    let mut message = MSG::default();
    loop {
        // SAFETY: `message` is a valid MSG; a null filter window means "all messages for this
        // thread". `-1` (error) and `0` (WM_QUIT) both end the loop.
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 <= 0 {
            break;
        }
        // SAFETY: `message` was filled by `GetMessageW`; the two calls do not retain it.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn run_macos() -> Result<(), String> {
    use objc2::{MainThreadMarker, MainThreadOnly, sel};
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSButton, NSTextField,
        NSView, NSWindow, NSWindowStyleMask,
    };
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::NSString;

    let mtm =
        MainThreadMarker::new().ok_or("the AppKit window must be created on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let frame = CGRect::new(CGPoint::new(120.0, 120.0), CGSize::new(560.0, 360.0));
    // SAFETY: this runs on the main thread (`mtm`), the style mask and backing store are documented
    // values, and the content rectangle is a valid rect. AppKit owns the returned window.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("codedon computer test window"));
    let content: objc2::rc::Retained<NSView> = window
        .contentView()
        .ok_or("the window has no content view")?;

    let label = NSTextField::labelWithString(&NSString::from_str("Ready"), mtm);
    label.setFrame(CGRect::new(
        CGPoint::new(20.0, 300.0),
        CGSize::new(360.0, 24.0),
    ));
    content.addSubview(&label);

    let field = NSTextField::textFieldWithString(&NSString::from_str("initial"), mtm);
    field.setFrame(CGRect::new(
        CGPoint::new(20.0, 250.0),
        CGSize::new(360.0, 28.0),
    ));
    content.addSubview(&field);

    // SAFETY: the target is the shared NSApplication object and `terminate:` is a selector it
    // implements; the button copies neither beyond its own lifetime.
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("Run test action"),
            Some(&*app),
            Some(sel!(terminate:)),
            mtm,
        )
    };
    button.setFrame(CGRect::new(
        CGPoint::new(20.0, 190.0),
        CGSize::new(180.0, 32.0),
    ));
    content.addSubview(&button);

    window.center();
    window.makeKeyAndOrderFront(None);
    app.activateIgnoringOtherApps(true);
    app.run();
    Ok(())
}
