//! The icon as somebody has it: the example runs on a desktop of its own, with a bar that shows icons.
#![cfg(target_os = "linux")]

use std::collections::{HashMap, HashSet};
use std::fs::{self, Permissions};
use std::future::poll_fn;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use pollster::block_on;
use tempfile::TempDir;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, SelectionNotifyEvent, WindowClass};
use x11rb::rust_connection::RustConnection;
use zbus::connection::Builder;
use zbus::export::futures_core::Stream;
use zbus::proxy::CacheProperties;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Structure, Variant};

const LONG: Duration = Duration::from_secs(10);
const PICTURES: &str = "wstack-tray-example-pictures";
const PAGE: &str = "https://page.example.org/?a=1&b=2";

/// Ends with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    /// Gives also its first line.
    fn start(command: &mut Command) -> (Self, String) {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        out.read_line(&mut line).unwrap();
        thread::spawn(move || out.lines().for_each(drop));
        (Self(child), line.trim().into())
    }
}

/// The bar: it hears of each icon.
struct Bar(Sender<String>);

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Bar {
    fn register_status_notifier_item(
        &self,
        item: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        // Some give only their path, and some only their name.
        let from = header.sender().unwrap();
        let path = if item.starts_with('/') {
            &item
        } else {
            "/StatusNotifierItem"
        };
        let _ = self.0.send(format!("{from}{path}"));
    }

    fn register_status_notifier_host(&self, _host: String) {}

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A desktop with a bar and with the icon of a pretended application.
struct Desk {
    bus: Connection,
    icons: Receiver<String>,
    /// What the application says, or nothing when it is gone.
    says: Arc<Mutex<Option<String>>>,
    folder: TempDir,
    tray: Process,
    screen: String,
    address: String,
    _others: [Process; 2],
}

fn serve(says: Arc<Mutex<Option<String>>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let mut asked = [0; 1024];
            let count = connection.read(&mut asked).unwrap();
            assert!(asked[..count].starts_with(b"GET /api/status HTTP/1.1\r\n"));
            if let Some(body) = says.lock().unwrap().as_ref() {
                let length = body.len();
                let head = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: application/json";
                let _ = write!(
                    connection,
                    "{head}\r\ncontent-length: {length}\r\n\r\n{body}"
                );
            }
        }
    });
    address
}

/// The example on this desktop, as if the process `started` was the one that systemd has started.
fn start(started: &str, screen: &str, address: &str, folder: &Path) -> Command {
    let mut tray = Command::new("sh");
    let start = format!("SYSTEMD_EXEC_PID={started} exec \"$0\" \"$@\"");
    tray.args(["-c", &start])
        .arg(env!("CARGO_BIN_EXE_wstack-tray-example"))
        .env("DISPLAY", screen)
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .env("XDG_RUNTIME_DIR", folder)
        // Without them it would start more programs on this bus.
        .envs([("NO_AT_BRIDGE", "1"), ("GIO_USE_VFS", "local")])
        .env_remove("WAYLAND_DISPLAY");
    tray
}

/// A desktop without a bar: what it runs on, its screen and the address of its bus.
fn desktop() -> ([Process; 2], String, String) {
    let mut screen = Command::new("Xvfb");
    screen.args(["-displayfd", "1", "-noreset", "-nolisten", "tcp"]);
    let (desktop, number) = Process::start(screen.stderr(Stdio::null()));
    let mut daemon = Command::new("dbus-daemon");
    let (daemon, address) =
        Process::start(daemon.args(["--session", "--nofork", "--print-address"]));
    ([desktop, daemon], format!(":{number}"), address)
}

impl Desk {
    /// The icon as systemd starts it.
    fn new(says: &str) -> Self {
        Self::with(says, "$$", |server| {
            vec![format!("http://{server}/api/status")]
        })
    }

    /// `started` is the process that systemd has started, and `arguments` those of the example for
    /// this server.
    fn with(says: &str, started: &str, arguments: fn(&str) -> Vec<String>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (others, screen, address) = desktop();
        let (hears, icons) = channel();
        let bus = Builder::address(address.as_str())
            .serve_at("/StatusNotifierWatcher", Bar(hears))
            // The icon answers on the thread that draws, which may be busy for a while.
            .method_timeout(LONG)
            .build();
        let bus = block_on(bus).unwrap();
        // Whoever is asked while it still connects to the bus never answers.
        let search = Builder::address(address.as_str()).method_timeout(Duration::from_secs(1));
        let search = block_on(search.build()).unwrap();

        // They write down what they were started with.
        let program = |name: &str, does: &str| {
            let program = folder.path().join(name);
            let text = format!("#!/bin/sh\ncd \"$(dirname \"$0\")\"\n{does}\n");
            fs::write(&program, text).unwrap();
            fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        };
        // One that was killed has left it.
        fs::create_dir_all(folder.path().join(PICTURES).join("old")).unwrap();
        program("firefox", "echo \"$*\" > opened");
        let run = "echo \"$*\" > run\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"";
        program("systemd-run", run);
        let path = format!("{}:/usr/bin:/bin", folder.path().display());
        let says = Arc::new(Mutex::new(Some(says.to_owned())));
        let mut tray = start(started, &screen, &address, folder.path());
        let tray = tray
            .args(arguments(&serve(Arc::clone(&says))))
            .env("PATH", path);
        let tray = Process(tray.spawn().unwrap());
        // The bar comes when the icon is on the bus. The library (0.5.93) never tells a bar of its icon when it
        // hears of the bar a moment before it has the bus itself.
        until("the icon is not on the bus", || is_there(&search));
        block_on(bus.request_name("org.kde.StatusNotifierWatcher")).unwrap();
        Self {
            bus,
            icons,
            says,
            folder,
            tray,
            screen,
            address,
            _others: others,
        }
    }

    /// The menu of the first icon that came to the bar, and the icon.
    fn menu(&self) -> (Proxy<'static>, Proxy<'static>) {
        let icon = self.icons.recv_timeout(LONG).expect("no icon came");
        let (name, path) = icon.split_at(icon.find('/').unwrap());
        let proxy = |path: String, interface| {
            let proxy = zbus::proxy::Builder::<Proxy<'_>>::new(&self.bus)
                .destination(name.to_owned())
                .path(path)
                .interface(interface)
                // The icon tells of its changes in a way of its own.
                .cache_properties(CacheProperties::No);
            block_on(proxy.build()).unwrap()
        };
        let item: Proxy<'static> = proxy(path.into(), "org.kde.StatusNotifierItem");
        let menu: OwnedObjectPath = block_on(item.get_property("Menu")).unwrap();
        (proxy(menu.to_string(), "com.canonical.dbusmenu"), item)
    }

    /// What the browser was started with.
    fn opened(&self) -> String {
        let opened = self.folder.path().join("opened");
        until("nothing was opened", || {
            fs::read_to_string(&opened).is_ok_and(|with| with.ends_with('\n'))
        });
        fs::read_to_string(opened).unwrap()
    }

    /// What wrote down how it started the browser, if it did.
    fn run(&self) -> PathBuf {
        self.folder.path().join("run")
    }
}

/// The name of the icon for the bar, which keeps by it which icons are shown, so it is the same after
/// each start, and the one for people.
fn names(icon: &Proxy<'_>) -> [String; 2] {
    ["Id", "Title"].map(|name| block_on(icon.get_property(name)).unwrap())
}

/// The word in the next of these signals of the icon.
fn told(icon: &Proxy<'static>, signal: &'static str) -> Receiver<String> {
    let (tell, news) = channel();
    let mut signals = block_on(icon.receive_signal(signal)).unwrap();
    thread::spawn(move || {
        let next = poll_fn(|cx| Pin::new(&mut signals).poll_next(cx));
        if let Some(message) = block_on(next) {
            let _ = tell.send(message.body().deserialize().unwrap());
        }
    });
    news
}

/// Whether a program on the bus has an icon.
fn is_there(bus: &Connection) -> bool {
    let ask = |name: &str, path, interface, what| {
        let answer = bus.call_method(Some(name), path, Some(interface), what, &());
        block_on(answer).ok()
    };
    let bus = "org.freedesktop.DBus";
    let names = ask(bus, "/", bus, "ListNames").unwrap();
    let names: Vec<String> = names.body().deserialize().unwrap();
    names.iter().any(|name| {
        let path = "/org/ayatana/NotificationItem";
        let below = ask(
            name,
            path,
            "org.freedesktop.DBus.Introspectable",
            "Introspect",
        );
        below.is_some_and(|below| {
            let below: String = below.body().deserialize().unwrap();
            below.contains("<node name=")
        })
    })
}

type Line = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// The lines of the menu with their numbers, each before those below it; one with a place for a
/// mark ends with `+` or `-`.
fn all_lines(menu: &Proxy<'_>) -> Vec<(i32, String)> {
    fn add(to: &mut Vec<(i32, String)>, lines: Vec<OwnedVariant>) {
        for line in lines {
            let (number, has, below): Line = Structure::try_from(line).unwrap().try_into().unwrap();
            let label = has
                .get("label")
                .map(|label| label.clone().try_into().unwrap());
            let mut label: String = label.unwrap_or_default();
            if has.contains_key("toggle-type") {
                let state = has
                    .get("toggle-state")
                    .map(|state| state.clone().try_into().unwrap());
                label += if state == Some(1i32) { " +" } else { " -" };
            }
            to.push((number, label));
            add(to, below);
        }
    }
    let ask = (0i32, -1i32, Vec::<&str>::new());
    let (_, (_, _, lines)): (u32, Line) = block_on(menu.call("GetLayout", &ask)).unwrap();
    let mut all = Vec::new();
    add(&mut all, lines);
    all
}

fn click(menu: &Proxy<'_>, label: &str) {
    let all = all_lines(menu);
    let line = all.iter().find(|line| line.1 == label);
    let (number, _) = line.unwrap_or_else(|| panic!("{label} is not in {all:?}"));
    let event = (*number, "clicked", Variant::from(0i32), 0u32);
    block_on(menu.call::<_, _, ()>("Event", &event)).unwrap();
}

/// What another program on this desktop would paste.
fn copied(screen: &str) -> Option<String> {
    let (x, screen) = RustConnection::connect(Some(screen)).unwrap();
    let root = x.setup().roots[screen].root;
    let atom = |name: &str| {
        let asked = x.intern_atom(false, name.as_bytes()).unwrap();
        asked.reply().unwrap().atom
    };
    let window = x.generate_id().unwrap();
    let kind = WindowClass::INPUT_OUTPUT;
    let nothing = CreateWindowAux::new();
    x.create_window(0, window, root, 0, 0, 1, 1, 0, kind, 0, &nothing)
        .unwrap();
    let (clipboard, text) = (atom("CLIPBOARD"), atom("UTF8_STRING"));
    x.convert_selection(window, clipboard, text, text, x11rb::CURRENT_TIME)
        .unwrap();
    x.flush().unwrap();
    let Event::SelectionNotify(SelectionNotifyEvent { property, .. }) = x.wait_for_event().unwrap()
    else {
        return None;
    };
    let answer = x.get_property(true, window, property, text, 0, 1000);
    // Without a property there is nothing to paste.
    let answer = answer.ok()?.reply().ok()?;
    String::from_utf8(answer.value).ok()
}

/// Waits until it is so.
fn until(what: &str, mut is: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is() {
        assert!(start.elapsed() < LONG, "{what}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn its_menu_says_how_the_application_is_and_does_what_it_is_given() {
    let mut desk = Desk::new(r#""all is well""#);
    let (menu, icon) = desk.menu();
    let expected = ["tray-icon tray app wstack-tray-example", "The example"];
    assert_eq!(names(&icon), expected);
    let pictures: String = block_on(icon.get_property("IconThemePath")).unwrap();
    let own = desk.folder.path().join(PICTURES);
    let is_own = Path::new(&pictures).starts_with(&own);
    assert!(is_own, "other icons have the usual one: {pictures}");
    assert!(!own.join("old").exists());
    // For a moment the menu has no lines.
    let first = |wanted: &str| {
        let is = || {
            all_lines(&menu)
                .first()
                .is_some_and(|line| line.1 == wanted)
        };
        until(wanted, is);
    };
    first("all is well");
    let labels: Vec<_> = all_lines(&menu).into_iter().map(|line| line.1).collect();
    assert_eq!(labels, ["all is well", "", "Open", "Copy", "", "Exit"]);

    // A bar may keep each picture that it is given, so the same one is not given again.
    let picture = || -> String { block_on(icon.get_property("IconName")).unwrap() };
    let before = picture();
    *desk.says.lock().unwrap() = Some(r#""all is still well""#.into());
    first("all is still well");
    assert_eq!(picture(), before);

    *desk.says.lock().unwrap() = None;
    first("it does not answer");
    assert_ne!(picture(), before);

    // There is no place for the picture for a while.
    fs::remove_dir_all(&own).unwrap();
    fs::write(&own, "").unwrap();
    *desk.says.lock().unwrap() = Some(r#""A & B are late""#.into());
    first("A & B are late");
    fs::remove_file(&own).unwrap();
    until("the picture did not come", || {
        fs::read_dir(&own).is_ok_and(|all| all.count() == 1)
    });

    // Lines come and go, and a click tells of the line as it is now.
    *desk.says.lock().unwrap() = Some(r#""well|Card:2 ms,*5 ms|no fan""#.into());
    let below = || -> Vec<_> { all_lines(&menu).into_iter().map(|line| line.1).collect() };
    let whole = [
        "well", "Card", "2 ms -", "5 ms +", "no fan", "", "Open", "Copy", "", "Exit",
    ];
    until("the lines did not come", || below() == whole);
    let numbers = || -> Vec<_> { all_lines(&menu).into_iter().map(|line| line.0).collect() };
    let before = numbers();
    *desk.says.lock().unwrap() = Some(r#""well|Card 2:*2 ms,7 ms|no fan""#.into());
    let whole = [
        "well", "Card 2", "2 ms +", "7 ms -", "no fan", "", "Open", "Copy", "", "Exit",
    ];
    until("the lines did not change", || below() == whole);
    assert_eq!(numbers(), before, "an open menu would have closed");
    click(&menu, "7 ms -");
    until("the line did nothing", || {
        copied(&desk.screen).as_deref() == Some("7 ms")
    });
    // The mark is the application's, whatever the bar does with it.
    until("the mark was changed", || below() == whole);
    *desk.says.lock().unwrap() = Some(r#""well""#.into());
    until("the lines did not go", || below().len() == 6);

    // A second one goes away by itself.
    let mut second = start("1", &desk.screen, &desk.address, desk.folder.path());
    assert_eq!(second.status().unwrap().code(), Some(3));

    click(&menu, "Open");
    assert_eq!(desk.opened(), format!("--new-window {PAGE}\n"));
    let run = fs::read_to_string(desk.run()).unwrap();
    assert!(run.starts_with("--user --scope "), "it ends with the icon");

    click(&menu, "Copy");
    until("nothing was copied", || {
        copied(&desk.screen).as_deref() == Some(PAGE)
    });

    let gone = told(&icon, "NewStatus");
    click(&menu, "Exit");
    let status = gone.recv_timeout(LONG).expect("the icon stays");
    assert_eq!(
        status, "Passive",
        "an application may go on without its icon"
    );
    until("it did not end", || {
        desk.tray.0.try_wait().unwrap().is_some()
    });
    assert!(desk.tray.0.wait().unwrap().success());
}

const WELL: &str =
    r#"{"app":"example","version":"1.2.3","health":"ok","problems":[],"state":"on"}"#;

#[test]
fn an_application_of_the_rig_has_its_words_its_point_and_its_menu() {
    let arguments = |server: &str| ["--application", server, PAGE].map(String::from).to_vec();
    let mut desk = Desk::with(WELL, "1", arguments);
    let (menu, icon) = desk.menu();
    let expected = ["tray-icon tray app wstack-tray-application", "example"];
    assert_eq!(names(&icon), expected);
    let labels = || -> Vec<_> { all_lines(&menu).into_iter().map(|line| line.1).collect() };
    // One that nobody can switch off says nothing about it.
    *desk.says.lock().unwrap() = Some(
        WELL.replace(r#","state":"on""#, "")
            .replace("1.2.3", "1.2.4"),
    );
    until("it has no state", || {
        labels()
            .first()
            .is_some_and(|first| first == "example 1.2.4 beží")
    });
    *desk.says.lock().unwrap() = Some(WELL.into());
    // The picture that goes with the line.
    let picture = |line: &str| -> String {
        until(line, || labels().first().is_some_and(|first| first == line));
        block_on(icon.get_property("IconName")).unwrap()
    };
    let well = picture("example 1.2.3 beží");
    let expected = [
        "example 1.2.3 beží",
        "",
        "Otvoriť example",
        "Kopírovať adresu",
        "",
        "Skryť ikonu (example beží ďalej)",
    ];
    assert_eq!(labels(), expected);
    let says = |text: Option<String>| *desk.says.lock().unwrap() = text;
    says(Some(WELL.replace("\"on\"", "\"off\"")));
    let off = picture("example je vypnutý");
    says(None);
    let gone = picture("example neodpovedá");
    let late = WELL.replace("[]", "[\"A & B mešká\"]");
    says(Some(late.replace("ok", "warn")));
    let warned = picture("example: A & B mešká");
    let all = HashSet::from([&well, &off, &gone, &warned]);
    assert_eq!(all.len(), 4, "each has its own");

    // systemd starts it again, until the other one is gone.
    let mut second = start("1", &desk.screen, &desk.address, desk.folder.path());
    let second = second.args(["--application", "127.0.0.1:1"]);
    assert_eq!(second.status().unwrap().code(), Some(1));

    click(&menu, "Otvoriť example");
    assert_eq!(desk.opened(), format!("--new-window {PAGE}\n"));
    click(&menu, "Kopírovať adresu");
    until("nothing was copied", || {
        copied(&desk.screen).as_deref() == Some(PAGE)
    });
    click(&menu, "Skryť ikonu (example beží ďalej)");
    until("it did not end", || {
        desk.tray.0.try_wait().unwrap().is_some()
    });
    assert!(desk.tray.0.wait().unwrap().success());
}

#[test]
fn without_a_page_it_is_the_one_of_the_server() {
    let arguments = |server: &str| ["--application", server].map(String::from).to_vec();
    let desk = Desk::with(WELL, "1", arguments);
    let (menu, _) = desk.menu();
    click(&menu, "Otvoriť example");
    let opened = desk.opened();
    let page = opened
        .trim_end()
        .strip_prefix("--new-window http://127.0.0.1:");
    let port = page.and_then(|page| page.strip_suffix('/'));
    assert!(
        port.is_some_and(|port| port.parse::<u16>().is_ok()),
        "{opened}"
    );
}

/// Whoever starts it in a terminal has the number of the terminal's process there.
#[test]
fn started_by_hand_it_opens_the_page_itself() {
    let desk = Desk::with(r#""x""#, "1", |server| {
        vec![format!("http://{server}/api/status")]
    });
    let (menu, _) = desk.menu();
    click(&menu, "Open");
    assert_eq!(desk.opened(), format!("--new-window {PAGE}\n"));
    assert!(!desk.run().exists());
}

/// Without a bar GTK draws the icon, and looks for each new picture in every place it was ever given.
/// After a day that took a whole core.
#[test]
fn a_new_picture_costs_no_more_than_the_first() {
    let folder = tempfile::tempdir().unwrap();
    let (_others, screen, address) = desktop();
    let mut tray = start("1", &screen, &address, folder.path());
    let ended = tray.arg("--many").output().unwrap();
    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success(), "{said}");
}

#[test]
fn without_a_desktop_it_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let mut alone = start("1", ":none", "unix:path=/none", folder.path());
    assert_eq!(alone.status().unwrap().code(), Some(1));
    let mut alone = start("1", ":none", "unix:path=/none", &folder.path().join("none"));
    assert_eq!(alone.status().unwrap().code(), Some(1));
    let mut alone = start("1", ":none", "unix:path=/none", folder.path());
    alone.env_remove("XDG_RUNTIME_DIR");
    assert_eq!(alone.status().unwrap().code(), Some(1));
}
