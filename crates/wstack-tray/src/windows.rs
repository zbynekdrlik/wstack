//! Windows: its loop of messages, and what it keeps of icons.
#![allow(unsafe_code)] // Windows' own functions

use crate::bar::{Bar, TURN};
use crate::choice::{Choice, Known, choice};
use crate::{Ended, Shown, Tray};
use std::io;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, HWND, LPARAM,
    WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, OpenMutexW,
    SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW,
    QS_ALLINPUT, RegisterWindowMessageW, SW_SHOWNORMAL, TranslateMessage,
};
use windows::core::{HSTRING, w};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

/// Where Windows keeps which icons are shown.
const ICONS: &str = r"Control Panel\NotifyIconSettings";
/// How often it is looked whether Windows knows the icon, and for how long.
const LOOK: Duration = Duration::from_millis(500);
const LOOKS: u32 = 120;
/// How long [`end`] waits for the icon to be gone.
const GONE: Duration = Duration::from_secs(5);

/// Of the session of the user, and closed when it is dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is ours and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn one_of(name: &str) -> HSTRING {
    HSTRING::from(format!("Local\\{name}"))
}

fn end_of(name: &str) -> HSTRING {
    HSTRING::from(format!("Local\\{name}-end"))
}

pub fn run(tray: Tray, look: Box<dyn FnMut() -> Shown + Send>) -> io::Result<Ended> {
    // SAFETY: plain calls; the names live over them.
    let (_one, is_there) = unsafe {
        let one = CreateMutexW(None, true, &one_of(&tray.name))?;
        let is_there = GetLastError() == ERROR_ALREADY_EXISTS;
        (Handle(one), is_there)
    };
    if is_there {
        tracing::info!("this session has the icon already");
        return Ok(Ended::ThereIsOne);
    }
    // SAFETY: as above.
    let end = Handle(unsafe { CreateEventW(None, false, false, &end_of(&tray.name))? });
    let mut bar = Bar::new(tray, look, None)?;
    let own = std::env::current_exe()?.display().to_string();
    let (mut looks, mut looked) = (0, Instant::now());
    loop {
        pump();
        if !bar.turn() {
            return Ok(Ended::ByHand);
        }
        if looks < LOOKS && looked.elapsed() >= LOOK {
            (looks, looked) = (looks + 1, Instant::now());
            match keep_shown(&own, &bar) {
                Ok(true) => looks = LOOKS,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "the icon may be hidden behind the arrow");
                    looks = LOOKS;
                }
            }
        }
        let most = TURN.as_millis() as u32;
        // SAFETY: the handle lives over the call, which ends when there is a message too.
        let woken = unsafe { MsgWaitForMultipleObjects(Some(&[end.0]), false, most, QS_ALLINPUT) };
        if woken == WAIT_OBJECT_0 {
            tracing::info!("another program ended the icon");
            return Ok(Ended::ByHand);
        }
    }
}

/// Ends the icon with this name that runs in this session, such as the one of the version before,
/// and waits until it is gone. Whether there was one.
///
/// # Errors
///
/// Fails when it is not gone within five seconds.
pub fn end(name: &str) -> io::Result<bool> {
    // SAFETY: plain calls; the names live over them, and the handles are ours.
    unsafe {
        let one = match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &one_of(name)) {
            Ok(one) => Handle(one),
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let start = Instant::now();
        // It is there a moment before it can be told anything.
        let end = loop {
            match OpenEventW(EVENT_MODIFY_STATE, false, &end_of(name)) {
                Ok(end) => break Handle(end),
                Err(error) if start.elapsed() > GONE => return Err(error.into()),
                Err(_) => std::thread::sleep(TURN),
            }
        };
        SetEvent(end.0)?;
        // It is the icon's until its thread ends.
        let gone = WaitForSingleObject(one.0, GONE.as_millis() as u32);
        if gone == WAIT_OBJECT_0 || gone == WAIT_ABANDONED {
            return Ok(true);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "the icon does not end",
    ))
}

/// Handles what Windows sent to the icon and its menu.
fn pump() {
    let mut message = MSG::default();
    // SAFETY: the message is ours and is filled before it is read.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Has the icon shown beside the clock as [`choice`] says; `true` when there is no more to do.
fn keep_shown(own: &str, bar: &Bar) -> io::Result<bool> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let icons = match user.open_subkey_with_flags(ICONS, KEY_READ) {
        Ok(icons) => icons,
        // Windows 10 has no such list.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(error) => return Err(error),
    };
    let known = icons.enum_keys().filter_map(Result::ok).filter_map(|key| {
        let icon = icons.open_subkey_with_flags(&key, KEY_READ).ok()?;
        Some(Known {
            program: icon.get_value("ExecutablePath").ok()?,
            shown: icon.get_value("IsPromoted").ok(),
            key,
        })
    });
    match choice(&known.collect::<Vec<_>>(), own) {
        Choice::Wait => return Ok(false),
        Choice::Leave => {}
        Choice::Show(key) => {
            let icon = icons.open_subkey_with_flags(key, KEY_SET_VALUE)?;
            icon.set_value("IsPromoted", &1_u32)?;
            add_again(bar)?;
            tracing::info!("the icon is shown beside the clock");
        }
    }
    Ok(true)
}

/// Windows looks at the choice only when the icon comes. The library takes it away and adds it when
/// it hears that there is a new bar.
fn add_again(bar: &Bar) -> io::Result<()> {
    let window = HWND(bar.icon().window_handle().cast());
    // SAFETY: plain calls; the window is the icon's, which is there.
    unsafe {
        let new_bar = RegisterWindowMessageW(w!("TaskbarCreated"));
        PostMessageW(Some(window), new_bar, WPARAM(0), LPARAM(0))?;
    }
    Ok(())
}

/// Puts `text` where the next paste takes it from.
pub fn copy(text: &str) {
    match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text)) {
        Ok(()) => tracing::info!(text, "copied"),
        Err(error) => tracing::error!(text, %error, "nothing was copied"),
    }
}

/// Opens the page at `url` in the usual browser.
pub fn open(url: &str) {
    // SAFETY: the texts live over the call.
    let opened = unsafe {
        let wide = HSTRING::from(url);
        ShellExecuteW(None, w!("open"), &wide, None, None, SW_SHOWNORMAL)
    };
    // A number over 32 when it worked.
    let code = opened.0 as isize;
    if code > 32 {
        tracing::info!(url, "opened");
    } else {
        tracing::error!(url, code, "nothing opened");
    }
}
