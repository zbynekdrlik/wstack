//! Windows: its loop of messages, and what it keeps of icons.
#![allow(unsafe_code)] // Windows' own functions

use crate::bar::{Bar, TURN, short};
use crate::choice::{Choice, Known, choice};
use crate::{Ended, Picture, Tray, Turn};
use std::io;
use std::sync::{Arc, LazyLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tray_icon::menu::ContextMenu;
use tray_icon::{TrayIcon, TrayIconBuilder};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, HWND, LPARAM, LRESULT, WAIT_ABANDONED,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, MUTEX_MODIFY_STATE, OpenEventW,
    OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass, ShellExecuteW};
/// A message as Windows has it, of the crate `windows` 0.62; `windows-sys` has the same behind a
/// pointer.
pub use windows::Win32::UI::WindowsAndMessaging::MSG as Message;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW,
    QS_ALLINPUT, RegisterWindowMessageW, SW_SHOWNORMAL, TranslateMessage, WM_CANCELMODE,
    WM_INITMENU,
};
use windows::core::{HSTRING, PCSTR, w};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE};

/// Takes a message, or leaves it to Windows.
pub type Before = Box<dyn FnMut(&Message) -> bool>;

/// Where Windows keeps which icons are shown.
const ICONS: &str = r"Control Panel\NotifyIconSettings";
/// Where Windows says which one it is.
const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
/// How often it is looked whether Windows knows the icon: often at first, and then for as long as it
/// takes, since the bar may come late.
const LOOK: Duration = Duration::from_millis(500);
const LOOKS: u32 = 120;
const LATER: Duration = Duration::from_secs(10);
/// How long [`end`] waits for the icon to be gone.
const GONE: Duration = Duration::from_secs(5);

/// The icon as the library has it.
pub struct Icon(TrayIcon);

impl Icon {
    pub fn new<A>(tray: &Tray<A>, menu: Option<Box<dyn ContextMenu>>) -> io::Result<Self> {
        let mut icon = TrayIconBuilder::new()
            .with_id(&tray.name)
            .with_menu_on_left_click(tray.click.is_none())
            .with_tooltip(short(&tray.first.over))
            .with_icon(icon_of(&tray.first.picture)?);
        if let Some(menu) = menu {
            icon = icon.with_menu(menu);
        }
        icon.build().map(Self).map_err(io::Error::other)
    }

    pub fn set_menu(&mut self, menu: Option<Box<dyn ContextMenu>>) {
        self.0.set_menu(menu);
    }

    pub fn set_picture(&mut self, picture: &Picture) -> io::Result<()> {
        let icon = icon_of(picture)?;
        self.0.set_icon(Some(icon)).map_err(io::Error::other)
    }

    pub fn set_over(&self, over: &str) -> io::Result<()> {
        self.0.set_tooltip(Some(over)).map_err(io::Error::other)
    }
}

fn icon_of(picture: &Picture) -> io::Result<tray_icon::Icon> {
    let icon = tray_icon::Icon::from_rgba(picture.pixels.clone(), picture.size, picture.size);
    icon.map_err(io::Error::other)
}

/// A function of a library, before it is known what it takes.
type Function = unsafe extern "system" fn() -> isize;

/// Of the session of the user, and closed when it is dropped.
struct Handle(HANDLE);

// SAFETY: a handle of the kernel is the same on every thread.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: it is ours and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// That the icon is this one's. It has to be let go on the thread that took it.
struct One(Handle);

impl One {
    /// Waits for it for so long.
    fn take(handle: Handle, most: Duration) -> Option<Self> {
        // SAFETY: the handle lives over the call.
        let taken = unsafe { WaitForSingleObject(handle.0, most.as_millis() as u32) };
        // Whoever had it may have been killed.
        (taken == WAIT_OBJECT_0 || taken == WAIT_ABANDONED).then_some(Self(handle))
    }
}

impl Drop for One {
    fn drop(&mut self) {
        // SAFETY: this thread has it.
        let _ = unsafe { ReleaseMutex(self.0.0) };
    }
}

fn one_of(name: &str) -> HSTRING {
    HSTRING::from(format!("Local\\{name}"))
}

fn end_of(name: &str) -> HSTRING {
    HSTRING::from(format!("Local\\{name}-end"))
}

pub fn run<A: Clone + PartialEq + 'static>(mut tray: Tray<A>, turn: Turn<A>) -> io::Result<Ended> {
    // SAFETY: a plain call; the name lives over it.
    let one = Handle(unsafe { CreateMutexW(None, false, &one_of(&tray.name))? });
    // For a moment another program may look whether there is one.
    let Some(_one) = One::take(one, TURN) else {
        tracing::info!("this session has the icon already");
        return Ok(Ended::ThereIsOne);
    };
    let end = end_of(&tray.name);
    let mut before = tray.before.take().unwrap_or_else(|| Box::new(|_| false));
    let mut bar = {
        let _sharp = Sharp::new();
        Bar::new(tray, turn)?
    };
    let window = HWND(bar.icon().0.window_handle().cast());
    let end = End::hear(&end, window)?;
    // SAFETY: the window is of this thread, and the function is there for good.
    if !unsafe { SetWindowSubclass(window, Some(hear), 1, new_bar() as usize) }.as_bool() {
        tracing::warn!("the log is not told of a new bar, and the menu is light");
    }
    let own = std::env::current_exe()?.display().to_string();
    let (mut looks, mut looked) = (0, Instant::now());
    let mut is_known = false;
    loop {
        pump(&mut before);
        // SAFETY: a plain call.
        if !unsafe { IsWindow(Some(window)) }.as_bool() {
            // As `taskkill` without `/F` does.
            tracing::info!("another program closed the icon");
            return Ok(Ended::ByProgram);
        }
        if !bar.turn()? {
            return Ok(Ended::ByHand);
        }
        if std::mem::take(&mut bar.is_to_add) {
            // The library does not add it again when there was no bar at the start.
            add_again(window)?;
        }
        let every = if looks < LOOKS { LOOK } else { LATER };
        if !is_known && looked.elapsed() >= every {
            (looks, looked) = (looks + 1, Instant::now());
            is_known = keep_shown(&own, window).unwrap_or_else(|error| {
                tracing::warn!(%error, "the icon may be hidden behind the arrow");
                true
            });
        }
        let most = TURN.as_millis() as u32;
        // SAFETY: the handle lives over the call, which ends when there is a message too.
        let woken =
            unsafe { MsgWaitForMultipleObjects(Some(&[end.event()]), false, most, QS_ALLINPUT) };
        if woken == WAIT_OBJECT_0 {
            tracing::info!("another program ended the icon");
            return Ok(Ended::ByProgram);
        }
    }
}

/// While it lives, a window that this thread makes is one that Windows does not stretch on a scaled
/// display. Such a window stays so, and so does the menu that the library opens from it. The windows
/// of the application are made after it, as the application wants them.
struct Sharp(DPI_AWARENESS_CONTEXT);

impl Sharp {
    fn new() -> Self {
        // SAFETY: a plain call.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for Sharp {
    fn drop(&mut self) {
        // It is nothing where Windows did not know the new one, before Windows 10 1703.
        if !self.0.is_invalid() {
            // SAFETY: it is what the thread had.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

/// Hears of [`end`], also while the menu is open: Windows gives the thread back only when that is
/// closed.
struct End {
    /// It stays set once it is.
    event: Arc<Handle>,
    closes: Option<JoinHandle<()>>,
}

impl End {
    fn hear(name: &HSTRING, window: HWND) -> io::Result<Self> {
        // SAFETY: a plain call; the name lives over it.
        let event = Arc::new(Handle(unsafe { CreateEventW(None, true, false, name)? }));
        let (heard, window) = (Arc::clone(&event), window.0 as isize);
        let closes = std::thread::Builder::new().name("tray end".into());
        let closes = closes.spawn(move || {
            // SAFETY: the handle lives over the call, and a window that is gone gets no message.
            unsafe {
                WaitForSingleObject(heard.0, INFINITE);
                let window = HWND(window as *mut _);
                let _ = PostMessageW(Some(window), WM_CANCELMODE, WPARAM(0), LPARAM(0));
            }
        })?;
        let closes = Some(closes);
        Ok(Self { event, closes })
    }

    fn event(&self) -> HANDLE {
        self.event.0
    }
}

impl Drop for End {
    fn drop(&mut self) {
        // SAFETY: the handle is ours.
        let is_told = unsafe { SetEvent(self.event.0) }.is_ok();
        if let (Some(closes), true) = (self.closes.take(), is_told) {
            let _ = closes.join();
        }
    }
}

/// Ends the icon with this name that runs in this session, such as the one of the version before,
/// and waits until it is gone. Whether there was one.
///
/// It finds only the icon of its own session, so whatever installs a new version calls it as the
/// user and not as the system. An icon that this crate did not make does not hear it, also when it
/// has the same name.
///
/// # Errors
///
/// Fails when it is not gone within five seconds, such as when what the application does with
/// a click takes longer.
pub fn end(name: &str) -> io::Result<bool> {
    let start = Instant::now();
    let mut is_told = false;
    loop {
        // SAFETY: plain calls; the names live over them, and the handles are ours.
        let one = unsafe {
            if !is_told && let Ok(end) = OpenEventW(EVENT_MODIFY_STATE, false, &end_of(name)) {
                SetEvent(Handle(end).0)?;
                is_told = true;
            }
            let rights = SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE;
            match OpenMutexW(rights, false, &one_of(name)) {
                Ok(one) => Handle(one),
                Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {
                    return Ok(is_told);
                }
                Err(error) => return Err(error.into()),
            }
        };
        if One::take(one, TURN).is_some() {
            return Ok(true);
        }
        if start.elapsed() > GONE {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the icon does not end",
            ));
        }
    }
}

/// Handles what Windows sent to the icon and its menu.
fn pump(before: &mut Before) {
    let mut message = Message::default();
    // SAFETY: the message is ours and is filled before it is read.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            if before(&message) {
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Has the icon shown beside the clock as [`choice`] says; `true` when there is no more to do.
fn keep_shown(own: &str, window: HWND) -> io::Result<bool> {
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
            add_again(window)?;
            tracing::info!("the icon is shown beside the clock");
        }
    }
    Ok(true)
}

/// Windows looks at the choice only when the icon comes. The library takes it away and adds it when
/// it hears that there is a new bar.
fn add_again(window: HWND) -> io::Result<()> {
    // SAFETY: plain calls; the window is the icon's.
    unsafe {
        PostMessageW(Some(window), new_bar(), OURS, LPARAM(0))?;
    }
    Ok(())
}

/// Marks the message of [`add_again`], which the library does not look at.
const OURS: WPARAM = WPARAM(1);

/// The message that a new bar sends to every window.
fn new_bar() -> u32 {
    // SAFETY: a plain call; the name is there for good.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// Tells the log of a new bar, for which the library adds the icon again, and has a menu that is
/// about to open in the user's colours. `bar` is the message of the bar.
unsafe extern "system" fn hear(
    window: HWND,
    message: u32,
    what: WPARAM,
    more: LPARAM,
    _: usize,
    bar: usize,
) -> LRESULT {
    if message != 0 && message as usize == bar && what != OURS {
        tracing::info!("the bar is new, and the icon is added again");
    }
    if message == WM_INITMENU {
        colour_menus();
    }
    // SAFETY: what Windows gave to this function.
    unsafe { DefSubclassProc(window, message, what, more) }
}

/// Has the menus of this program dark where the user has chosen dark programs, and light otherwise.
/// Done for each menu, so that the choice of now counts, and only in a program that has a menu here:
/// Windows knows it for the whole program alone.
fn colour_menus() {
    /// `RefreshImmersiveColorPolicyState`: reads the user's choice.
    type Read = unsafe extern "system" fn();
    /// `SetPreferredAppMode`, which Windows 10 1809 has as `AllowDarkModeForApp`: 1 allows it in both.
    type Allow = unsafe extern "system" fn(i32) -> i32;
    /// `FlushMenuThemes`: the next menu is drawn anew.
    type Flush = unsafe extern "system" fn();
    /// Windows has no name for them, and before 1809 these numbers were something else.
    static THEIRS: LazyLock<Option<(Read, Allow, Flush)>> = LazyLock::new(|| {
        let windows = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(WINDOWS, KEY_READ)
            .and_then(|windows| windows.get_value::<String, _>("CurrentBuildNumber"));
        if !windows.is_ok_and(|build| build.parse().is_ok_and(|build: u32| build >= 17_763)) {
            return None;
        }
        // SAFETY: the library is Windows' own and stays, and the functions are of these types since
        // that build.
        unsafe {
            let library = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32);
            let library = library.ok()?;
            let numbered = |number: usize| GetProcAddress(library, PCSTR(number as *const u8));
            Some((
                std::mem::transmute::<Function, Read>(numbered(104)?),
                std::mem::transmute::<Function, Allow>(numbered(135)?),
                std::mem::transmute::<Function, Flush>(numbered(136)?),
            ))
        }
    });
    if let Some((read, allow, flush)) = *THEIRS {
        // SAFETY: as above.
        unsafe {
            read();
            allow(1);
            flush();
        }
    }
}

/// Puts `text` where the next paste takes it from.
pub fn copy(text: &str) {
    let letters = text.chars().count();
    match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text)) {
        Ok(()) => tracing::info!(letters, "copied"),
        Err(error) => tracing::error!(letters, %error, "nothing was copied"),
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
