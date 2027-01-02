# wstack

Shared Rust parts around a web page: HTTPS, the page in the program, login, the door to an application's state, listening in the browser, a live picture in a page, the talk between a surface and a mixer, a state that is kept, a program's log, notifications to a phone, the tray icon, look and controls. And what installs such an application on Windows.

An application takes a part by a tag, and of the part only the half that it needs:

```toml
# the server
wstack-https = { git = "https://github.com/zbynekdrlik/wstack", tag = "v0.41.0", features = ["serve"] }
# the page, compiled to WebAssembly
wstack-https = { git = "https://github.com/zbynekdrlik/wstack", tag = "v0.41.0" }
```

| Part | Without a feature | Features |
|---|---|---|
| `wstack-https` | `Https`, how it stands with the public name | `serve`: listens, gets the certificate from Let's Encrypt by a record at Cloudflare, renews it, and shares the port with other programs of the computer |
| `wstack-page` | gives a browser the page that Trunk built and the program carries: what kind each file is, how long it is kept, and a loader that says when the program did not come | |
| `wstack-listen` | the rules of when a page plays, connects and gives up | `encode` (server): an Opus packet of 20 ms of sound; `send` (server): no page falls behind or stays for ever; `play` (page): the player with its volume and limiter |
| `wstack-login` | what the two halves say to each other | `serve`: the PINs, the logins, and a guard that makes guessing slow; `page`: logs in and out, and asks who is in |
| `wstack-state` | the messages of the door to an application's state, and how a client follows it | `link`: the way from the server to whoever owns the state, in the same program or at a socket of Linux; `serve` (server): the door over HTTP and WebSocket, with its description; `page`: a page's end of it, which comes back by itself, for Leptos 0.8 |
| `wstack-mixer` | what a surface and a mixer say to each other: strips and what each can do, faders, steps, ramps, the frames of levels and sound, and a song that is played into a strip | `serve`: a mixer's side, with its keys, its checks and the queue of what there is to do; `follow`: a surface's side, for a program |
| `wstack-keep` | keeps an application's state in a file through a crash and a loss of power, and says when it is time to write; with a file for each version, for who can go back to the one before; makes a file, such as a key, once and for good | |
| `wstack-log` | a program's log: a file for each day, or the console, and a panic is in it | |
| `wstack-push` | a device and a notification, as the halves say them, and the service worker that shows it | `serve`: the key, the check of what a browser sends, the encryption and the sending; `page`: whether this device is on, turning it on and off, and Android's offer to install the page, for Leptos 0.8; `phone`: a device for the tests of an application, which reads what was sent to it |
| `wstack-tray` | the icon beside the clock with its menu, on Windows and on Linux | |
| `wstack-install` | the scripts that install an application on Windows, keep its programs running, update it and go back to the version before | |
| `wstack-look` | how a control's way is shared among its values, how a finger moves a fader, how a level falls, what is asked for and not answered yet, what is typed on a keypad | `page`: our colours, letters and controls, and the page that wants a PIN, for Leptos 0.8; `letters` (on by default): the letters, 90 kB |
| `wstack-view` | what a page decides about a live picture, what the three say to each other, and the program's end of the socket | `card` (Linux with an NVIDIA card): takes a picture from the card and encodes it there; `serve` (server): gives it to every page, and in fewer bits to a narrow line; `page`: decodes it into a canvas, or parts of it into several |

The server serves the page that it has on its own port under the public name too:

```rust
let site = wstack_https::Site {
    name: "page.example.org".into(),
    address: ([0, 0, 0, 0], 443).into(),
    app: "example".into(),
    no_token: "there is no token of Cloudflare: `example token` takes it".into(),
};
let store = wstack_https::Store::new(&data.join("tls"));
// It never ends; whoever drops it ends it.
wstack_https::serve(site, store, router, |https| status.set(https)).await;
```

Several programs of one computer can do this at the same port, each under its own name. There is nothing to configure, only the address has to be the same in all of them: whoever has the port passes on, before the handshake, who asks for the name of another one, so every key stays with its program, and each page knows where its visitor is. When the program with the port ends, another one takes it at once; whoever it passed on has to connect anew. All of them need this part from 0.31.0 on, and on Windows each needs the port open in the firewall, because any of them can have it. A tunnel that leads to the port has to ask for the name of the page (`originServerName` of cloudflared): with `localhost` or an address it gets the program that has the port just then.

The page is a part of the program, so that both are always of one version:

```rust
#[derive(rust_embed::Embed)]
#[folder = "../ui/dist"]
struct Built;

fn files(name: &str) -> Option<Cow<'static, [u8]>> {
    Built::get(name).map(|file| file.data)
}

// `None` is what the page does not have. For the addresses that only the page itself knows there is
// `wstack_page::file(files, "index.html", &request)`.
let router = router.fallback(async |request: Request| {
    wstack_page::answer(files, &request).unwrap_or_else(|| not_found())
});
```

The page's `index.html` has an element `loading` and one `failed`, the second with `hidden` and in the words of the application, and its `Trunk.toml` the loader, which `answer` gives too:

```toml
[build]
pattern_script = '''
<script type="module" src="{base}wstack-load.js" data-js="{base}{js}" data-wasm="{base}{wasm}"
  onerror="document.getElementById('loading').hidden = true; document.getElementById('failed').hidden = false"></script>
'''
pattern_preload = '<link rel="modulepreload" href="{base}{js}">'
```

[pages/listen](pages/listen/index.html) is such a page. `trunk serve` has no such file; a page is looked at through its server.

A page that listens must load itself anew when the application was updated: the address of the player's limiter changes with each version. How a page listens is shown by [pages/listen](pages/listen/src/main.rs), and the server's side by [pages/serve](pages/serve/src/main.rs). A browser plays only on `https://` or on its own computer, and only after a key was pressed.

With a listener of its own, or several names on one, an application takes only the certificates:

```rust
let store = wstack_https::Store::new(&data.join("tls")).token_in(&credential);
let of = |name: &str, store| {
    wstack_https::keep(name.into(), "example", no_token.clone(), store, tell.clone())
};
let names = vec![of("page.example.org", store.clone()), of("old.example.org", store.also("old.example.org"))];
// rustls's own configuration, for any listener.
let config = wstack_https::config(Arc::new(wstack_https::ByName(names)))?;
```

The port too can be shared by whoever listens by themselves:

```rust
// The function is asked for everybody who comes, with where they are and which address they
// reached, and the last one is told why nobody gets in, or `None`.
let allow = |from: SocketAddr, to: SocketAddr| !refused.contains(to.ip());
let names = vec!["page.example.org".into()];
let mut port = wstack_https::Shared::open(address, names, allow, |why| status.port(why));
loop {
    // Before the handshake. `visit.stream` is for a `tokio_rustls::TlsAcceptor` with `config`.
    let visit = port.accept().await;
    tokio::spawn(answer(visit.stream, visit.from));
}
```

A page that has to open on an iPad with iOS 12 too takes `store.for_old_devices()`: a certificate that such a device would not trust is then shown only when the one before ends.

The login is a router beside the application's own, and a `Door` that says whose request it is:

```rust
let login = Arc::new(wstack_login::Login::open(&data.join("login"), None)?);
let door = wstack_login::Door::new(login, "example", |_| vec!["everybody".into()]);
let router = router.merge(door.routes());
// In each handler that is not for everybody, WebSockets too. A socket stays open after a logout:
// close it when `door.over(&headers, &name)` returns.
let name = door.who(&headers)?;
// It has to know where a try comes from.
axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?;
```

A PIN is set by a command of the application, such as `example pin 1234`, and counts at once. Do not set one at every start: that ends all logins.

```rust
wstack_login::Pins::new(&data.join("login"), None).set("everybody", &pin)?;
```

Whoever writes down who came gives the door a function, and whoever checks the live server without a PIN gives the login a key of 32 random bytes that only the server can read:

```rust
let login = Login::open(&data.join("login"), None)?.passes(key);
let door = door.telling(|event| match event.what {
    What::In { name, .. } => record(name, event.address, event.headers.get("user-agent")),
    // What was typed as a name may be somebody's PIN, so it is better not written down.
    _ => {}
});
// In the program that checks: the cookie `example` with this value is in for ten minutes.
let value = wstack_login::pass(&key, "check", Duration::from_secs(600));
```

The page is `PinPage` of `wstack-look`, a keypad for a finger that a keyboard works too:

```rust
use wstack_login::{Tried, page};

let enter = move |pin: String| async move {
    let tried = page::enter(None, &pin).await;
    if let Tried::In(_) = tried {
        // Show the application's own page.
        is_in.set(true);
    }
    tried.refused()
};
// Without `digits` there is a key ENTER, for PINs of different lengths.
view! { <PinPage name="Example" under="Engineer PIN" version digits=4 enter /> }
```

[pages/login](pages/login/src/main.rs) is such a page.

The door to an application's state gives whoever connects the whole state, then every change, and takes commands on the same connection. An application names its types once and answers each command once:

```rust
enum Lamp {}
impl wstack_state::Api for Lamp {
    const NAME: &'static str = "lamp";
    type State = Light; // with a number that grows by one with every change
    type Command = Command; // #[serde(tag = "name", content = "args")]
    type Warning = Never;
    type Code = Why; // its own reasons and those of the door
    type Told = Never; // what clients tell all the time, without an answer
    type Ask = Never; // what else the server asks the owner for
}
// The server; the owner of the state takes `requests`. In another process: `Link::to(socket)` here,
// and there `wstack_state::serve_socket(bind(&socket)?, link)`.
let (link, requests) = wstack_state::Link::<Lamp>::new();
let router = wstack_state::Door::new(link).domains(&["example.org"]).router(about, own, page);
let service = router.into_make_service_with_connect_info::<SocketAddr>();
// Without `set_nodelay` each answer comes 40 ms late: it waits until the change before it is
// confirmed. `wstack_https::serve` does it by itself.
use axum::serve::ListenerExt;
let listener = listener.tap_io(|stream| drop(stream.set_nodelay(true)));
axum::serve(listener, service).await?;
```

It is under `/api/v1`: `state`, `ws`, what the application adds (`own`, a router of `aide`), and the description of all of it in `docs`, `openapi.json` and `messages.json`. A page from elsewhere is refused. A program or a page follows the messages with `Follower`. A whole small application is in [the tests](crates/wstack-state/tests/common/mod.rs).

A page has all of it as signals of Leptos. It connects again by itself, says when the state may be old, tells a refusal in the application's words, and loads itself anew when the server has another version:

```rust
use wstack_state::page::{Page, Remote};

// Once, at the root of the page. `words` makes of a refusal or a warning what the person reads.
let remote = Remote::<Lamp>::start(Page {
    client: concat!("page ", env!("CARGO_PKG_VERSION")).into(),
    version: env!("CARGO_PKG_VERSION"),
    status: "/api/status", // where the server says its version
    words,
});
let percent = remote.show(|light| light.percent);
view! {
    <main class:old=move || remote.is_away.get()>{percent}</main>
    <p role="status">{move || remote.notice.get()}</p>
    <button on:click=move |_| remote.send(Command::Percent { percent: 40 })>"40 %"</button>
}
```

What is pressed without a connection is not done later. `remote.ask` in place of `send` says what came of it. What is not in the state is asked for with `page::get`, which loads the page anew when somebody on the way, such as Cloudflare Access, wants a sign-in, or with `page::ask`, which never does and says that one has to sign in: that one is for asking again and again. [pages/state](pages/state/src/main.rs) is such a page.

A server can have several doors, each with a state of its own: `Door::router` is nested at a path, `.nest_service("/show/sunday", door.router(…))` (with `.nest` its page would not be at `/show/sunday/`), and the page follows it with `Remote::start_at("/show/sunday/api/v1", page)`. A page knows that path from its own address only when it runs; `status` is given then as `format!("{show}/api/status").leak()`. A door that lies `beside` another one is behind both, so both need the same `domains`.

A mixer says by a `Desk` which strips it has, what each can do and how it stands, and gets what is asked of it out of one queue. Nobody else has to know anything of it before:

```rust
use wstack_mixer::serve::{Desk, Job, Keys};

let (desk, mut jobs) = Desk::new("Hall", env!("CARGO_PKG_VERSION"));
desk.list("Sunday", strips)?; // `wstack_mixer::Strip`, made of the set-up
desk.ready(Ok(()));
// Under `/api/v1`: `ws` and `state` of `wstack-state`, `live`, `docs`. `page` is beside it.
let router = desk.router(Keys::new(key, Some(key_that_may_only_read))?, &["example.org"], page);
// In a thread beside that of the sound. A command here fits the list that came before it.
while let Some(job) = jobs.blocking_recv() {
    match job {
        _ if job.is_abandoned() => {}            // the surface was told that nobody answers
        Job::List(list) => {}                    // from now on these strips
        Job::Step(step) => step.done(),          // all writes in one block of sound
        Job::Ramp(ramp) => ramp.started(),       // `Level::on_the_way` says where it is when
        Job::Play(play) => {}                    // a surface plays into a strip, see below
        Job::Wanted(wanted) => {}                // which sounds and levels somebody wants
    }
}
// Whenever something is new: `desk.now("voc1", |now| now.fader = …)`, `desk.peaks(list, &peaks)`,
// `desk.loudness(list, &places)`, `desk.sound("voc1", "before", &block)`.
```

A device says with `state` whether it runs, and with `does` what it is busy with, in a word such as `waits` or `knows` that the mixer and its surfaces agree on by themselves. A surface that does not know a word never takes it for "ready".

Step and ramp are checked already: the version of the list, the strip, what it can, and the range. What only the mixer knows, such as a plug-in that still starts, it answers with `answered` or `refused`. The server is started as that of `wstack-state` above, with `set_nodelay`. The mixer's own page goes through its login: a layer around the router puts `May::Write` into the request's extensions.

A surface that is a program follows it with `follow::Surface`, which connects again by itself. A command that could not be sent is never done later, and one without an answer says that nobody knows:

```rust
let (surface, mut live) = wstack_mixer::follow::Surface::open("http://10.0.0.5:8931", &key, "hub")?;
let seen = surface.seen(); // the state, and why it may be old
surface.wish(Wishes { peaks: true, loudness: true, sound: vec![] });
let left = surface.set(list, "scene Sermon", Rule::All, writes).await?;
surface.ramp(list, "scene Sermon", "voc1", Level::Down, 3000).await?;
```

Levels and sound come out of `live`. What a surface does not take in time is left out: of what is listened to 50 ms wait, of a recording 500 ms, and the number of the first sample in each frame shows a hole. Both sides together are in [the tests](crates/wstack-mixer/tests/public/mixer.rs).

A surface can play sound into a strip, such as a song for a rehearsal. The strip says in its `can.play` which rates it takes and how many channels; nothing here turns one rate into another. One plays at a time, and the state says who, and how the last one has ended:

```rust
let play = Play { set_up: list, strip: "song".into(), by: "review".into(), rate: 96_000, channels: 2 };
let mut playing = surface.play(play, from).await?; // `from`: the sample in the song where it begins
while let Some(samples) = file.next() {
    playing.send(&samples).await?; // waits while 500 ms are on their way
}
let end = playing.finish().await; // `playing.head()` says meanwhile which sample is heard
```

The mixer gets a `Job::Play` and answers with `started()` or `refused(no)`. Out of the `Feed` that it has then it takes sound, holes and the end, beside the thread of the sound: `take()` has a lock and does not wait. It says with `heard` how far it is, and decides itself when sound is late. After `End(Finished)` it plays what it has, goes on asking, and drops the `Feed` when all was heard. Every other end, before that or after it, means quiet now, without a click: the surface has stopped or vanished, and another may play there. A surface that sends nothing keeps the strip until the mixer ends it as `Late`.

A state outlives a restart in a file that is replaced whole. The application says when something changed and writes from the thread that it chooses; there is no thread and no clock in the part:

```rust
let pace = Pace { rest: Duration::from_millis(500), most: Duration::from_secs(5) };
let (mut keep, found) = Keep::open(data.join("state.json"), pace)?;
let state = match found {
    Found::State(state) => state,
    Found::Nothing => State::default(),
    // It lies beside now, and nothing is written over it. Say so; it is said until the first `write`.
    Found::Unreadable { aside, why } => { error!(%why, ?aside, "the state does not read"); State::default() }
};
// Whenever something changed:
keep.changed(Instant::now());
// In a loop. An error is told, and it is due again by itself:
if keep.is_due(Instant::now()) { keep.write(&state, Instant::now())?; }
```

An application that can go back to the version before, as `wstack-install` does by itself, takes `Keep::of_version`. Each version writes a file of its own beside the others, `state.1.2.3.json`, and begins with the newest state that it can read, of whatever version:

```rust
let (mut keep, newest) = Keep::of_version(&data.join("state.json"), env!("CARGO_PKG_VERSION"), pace)?;
for one in &newest.unread { warn!(file = ?one.file, why = %one.why, "newer, and this version cannot read it"); }
let state = match newest.state {
    Some(state) => state,
    None if newest.unread.is_empty() => State::default(),
    // None of them reads. Nothing was moved: the version before still finds its own.
    None => bail!("no settings that this version can read"),
};
```

`state.json` itself is read as one of them and never written, so a file from before `of_version`, or one that a person puts there, counts when it was written last. Whoever copies an old file there has to give it a new time, or take the others away; whoever copies the whole folder has to copy the times, too (`cp -a`, `robocopy`). What only the newer version knows is lost when the one before has written meanwhile: `newest.own` names the file that still has it, and the first write keeps that as `.old1`. A file that may be there and cannot be read is an error, as with `open`. Where `state.json` is a link to another disk, lay a file with a state there before the first start: as long as there is none, it is told as unread. Nobody cleans up the files of old versions. A file can read and still be beyond what this version allows, such as a fader higher than it goes: `Keep::of_version_that` takes a check as well, `|state: &State| -> Result<(), String>`, and passes by what it refuses. Whoever checks only afterwards and ends would end at every start. Refuse only what this version can never use, because the next file can be of long ago: what no longer fits for another reason, such as a strip that is gone from the set-up, is better left out afterwards. `write` does not ask the check, so the application holds its state within the same limits. A new version that goes on with a default, although there are files, makes that the newest state for the version before, too.

JSON has no infinite number: a state with -∞ in it is refused and not written, and in an `Option` it comes back as `None`, so it needs a word of its own. A file of another shape goes through `wstack_keep::replace(file, content, For::Everybody)`, and with `For::Owner` nobody else can read it.

The log begins with the program, and what still waits is written when it is dropped:

```rust
let _log = wstack_log::start("example", env!("CARGO_PKG_VERSION"), Some(&data.join("logs")), "info")?;
```

Without a folder it goes to the console, for systemd. No thread waits for the disk, but a line still costs memory and a lock: the sound thread says nothing. A panic is on the disk before the program ends.

The icon beside the clock is a program of its own in the user's session, with the words and the picture of the application: [its example](crates/wstack-tray/examples/tray.rs). Its menu is given anew with each look at the application, and only what is different in it is changed.

An application of the rig, which says at `/api/status` how it is, has the words, the colours and the menu ready, in Slovak:

```rust
let ended = Application {
    name: "example",
    program: env!("CARGO_BIN_NAME"),
    server: &args.server,       // 127.0.0.1:8080
    page: args.url.as_deref(),  // as others open it; without it, the server's
    picture: pixel,             // fn(x, y) -> Option<[u8; 3]>, 32 by 32
}
.run(); // an icon that is there already is an error, so systemd tries again
```

The controls draw the numbers they are given, and give back what somebody sets:

```rust
use wstack_look::page::{Asked, Fader, Level, look};

look(); // once, before anything is drawn
const GAIN: Setting = Setting::new(Scale::even(-60.0, 12.0), Unit::Db);
// The server keeps the value. `Asked` sends the newest alone, one at a time, and shows it meanwhile.
let gain = Asked::new(told, move |value, answer| server.set_gain(value, move || drop(answer)));
view! {
    <Fader label="Voice" setting=GAIN value=Signal::derive(move || gain.shown()) set=move |new| gain.set(new) home=0.0>
        <Level scale=GAIN.scale value=level top=true />
    </Fader>
}
```

The look is turquoise. A page may have another theme, `blue`, by an attribute. All colours are variables (`var(--panel)`), the same names in each theme. A page with letters of its own takes `default-features = false, features = ["page"]`.

```html
<html lang="sk" data-ws-theme="blue">
```

The sizes of text and the corners have names too, the same in every theme. The parts take them, so an application's own part beside one of ours is like it:

| Text | | Corner | |
|---|---|---|---|
| `--text-tiny` | 11.5 px: a mark on a small picture, a number on a key | `--round-mark` | 4 px: a mark, a track |
| `--text-note` | 13 px: a time, a count, a hint | `--round-key` | 9 px: keys, rows and fields |
| `--text-base` | 14 px: keys, rows, forms | `--round-panel` | 12 px: panels, menus, dialogs, messages |
| `--text-read` | 16 px: what is read, and a field on a phone (iOS makes the page bigger for a smaller one) | `--round-sheet` | 18 px: the upper corners of a sheet |
| `--text-head` | 18 px: the name of a part of the page or of a dialog | | |
| `--text-big` | 24 px: the one large thing on a page | | |

An application that gives one of them a value of its own on `:root` has it in our parts too.

A page that a server writes, with no program in it, has the same colours and sizes from `wstack_look::PAGE`, which needs no feature: it goes into a `<style>` in front of the page's own rules.

Its parts are classes on the application's own elements. What is on is said once, for the eye and for a reader:

```html
<!-- also ws-quiet and ws-icon; words beside a picture stand in an element -->
<button class="ws-button" aria-pressed="true"><svg>…</svg><span>Follow</span></button>
<div class="ws-modes" role="group" aria-label="Mode">
  <button class="ws-live" aria-pressed="true">Live</button> <button class="ws-edit" aria-pressed="false">Edit</button>
</div>
<!-- with ws-live it is on the screens; that is said in words elsewhere -->
<button class="ws-row" aria-current="true"><span>Name</span><i>11</i></button>
<label class="ws-field"><svg>…</svg><input aria-label="Search"></label> <input class="ws-field">
<button class="ws-row ws-two"><span>Name<small>what is said quietly</small></span></button>
<!-- in a form; `ws-main` is what it is for, `ws-bad` cannot be taken back, both at once is the key of a question -->
<label class="ws-named"><span>Name</span><input class="ws-field"></label>
<label class="ws-named"><span>List</span><div class="ws-select"><select class="ws-field">…</select></div></label>
<label class="ws-tick"><input type="checkbox"><span>Show it</span></label>
<div class="ws-foot">
  <button type="button" class="ws-button ws-bad">Delete</button> <button class="ws-button ws-main">Save</button>
</div>
<!-- the bar of a phone; the application says where it stands, and how high it is by --ws-bar -->
<nav class="ws-tabs"><a href="/" aria-current="page"><svg>…</svg><span>Songs</span></a> …</nav>
```

What lies over the page behaves too: the focus, Escape, one over another, the keyboard of a phone.

```rust
use wstack_look::page::{Dialog, How, Menu, Message, Said};

view! {
    // At the end of the page. While `beside` is true, a value or a signal, a press beside it closes it. `sheet=true`: from the lower edge.
    // `cross` and the menu's `button_attrs` take attributes: `vec![view! { <{..} data-role="close" /> }.into_any_attr()]`.
    <Dialog name="Edit" open close=move || open.set(false) closes="Close"> <form>…</form> </Dialog>
    <Menu label=|| "Screens"> <a class="ws-row" href="/stage"><span>"Stage"</span></a> </Menu>
    // Once in the page: `said.set(Some(Said::new(How::Good, "It is saved")))`.
    // `.with_key("Undo", move || undo())` puts a key in it, and `.staying()` keeps it until it is pressed or something else is said.
    <Message said />
}
```

They are on [pages/parts](pages/parts/src/main.rs).

The controls are on [pages/look](pages/look/src/main.rs). Without `page` nothing needs Leptos, so an application with another version of it, or with faders of its own, takes `finger` and the rest alone.

A live picture has three programs. The one at the graphics card is a few lines around the part, with a unit of its own, because the card's driver may take it down:

```rust
fn main() -> Result<Infallible, Box<dyn Error>> {
    let mut source = Source::new(ShareName::new("example/picture")?, "/run/example/picture.sock");
    // The web server has to be in this group.
    source.group = Some(985);
    wstack_view::card::run(&source).map_err(Into::into)
}
```

A driver that hangs ends no program, so systemd does it: `run` tells it when the sockets are there, and that it works for as long as nothing is stuck.

```ini
[Service]
Type=notify
WatchdogSec=30
Restart=always
```

The web server gives it to every page that may see it. The program encodes only while a page watches:

```rust
let view = View::new(Path::new("/run/example/picture.sock"), &Rates::default());
// The route is the application's. It takes an `Upgrade` and looks at the login first, so that a page
// can tell a login that has ended from a server that is gone.
let picture = async move |headers: HeaderMap, page: wstack_view::Upgrade| {
    let name = door.who(&headers)?;
    // The page is let go when this returns.
    let until = async move { door.over(&headers, &name).await };
    Ok::<_, StatusCode>(view.answer(page, until))
};
```

The page gives a canvas and says in its own words why there is no picture:

```rust
// It plays until it is dropped.
let player = Player::new(canvas, "/ws/picture", move |now: &Shown| shown.set(now.clone()));
```

The picture is the size it has on the card; on the page the canvas is as large as CSS says, and what the application draws over it, or does with a click, is its own. `Player::of` puts parts of the one picture into several canvases, which stand where the page wants them. A browser decodes only on `https://` or on its own computer. While pictures come and the page is seen, the player keeps the screen of the computer on, where the browser can (Chrome, Safari since 16.4, Firefox since 126). [pages/view](pages/view/src/main.rs) is such a page, [pages/serve](pages/serve/src/picture.rs) the server's side, and [examples/card](crates/wstack-view/examples/card/main.rs) the program, which can also draw a picture to try it with.

Who listens to the sound of that picture with `wstack-listen` hears it later than it would be seen, because the player keeps a store against gaps. So that both belong together, each packet gets the time of its first sample, by the clock that the pictures have (`PictureHead::grid_ns`), and the picture waits for it:

```rust
// The server, instead of the bare packet.
socket.send(Message::Binary(wstack_listen::timed(unix_ns, &packet).into())).await?;

// The page, instead of `play::feed`, and once for the player of the picture.
play::feed_timed(&message);
player.follows(play::heard);
```

While nobody listens, or the sound breaks off, each picture is shown at once. A loudspeaker whose delay the system does not know, as some with Bluetooth, is late by that much.

On Windows an application is installed by the scripts that `wstack-install` carries. It has the crate as a dev-dependency and an example of one line, which its CI runs for the folder of the bundle; so the scripts are of the version in `Cargo.lock`:

```rust
fn main() -> std::io::Result<()> {
    wstack_install::write("bundle".as_ref(), env!("CARGO_PKG_VERSION"))
}
```

Beside them and the programs lies an `app.ps1` of the application's own, in plain ASCII, which says what there is to install. Only `Name`, `Programs` and `Port` have to be there:

```powershell
@{
    Name = 'example'              # of its tasks and its firewall rules
    Folder = 'Example'            # in ProgramData, when it is not the name
    Programs = @(
        @{ Task = 'server'; Exe = 'example.exe'; Arguments = '--root "{root}"'; Listens = 'LocalSubnet'; GraceS = 15 }
        @{ Task = 'ears'; Exe = 'example-ears.exe'; Place = 'ears' }
        @{ Task = 'sound'; Exe = 'example-sound.exe'; Stays = $true }
        @{ Task = 'icon'; Exe = 'example-tray.exe'; Always = $false; End = '--end' }
    )
    Others = @('example-record.exe')
    Port = @{ File = 'config.toml'; Section = 'server'; Key = 'port'; Default = 8940 }
    Folders = @{ 'logs' = 'Users'; 'tls' = 'User'; 'config.toml' = 'Users' }
    Files = @{ 'config.toml' = 'config.default.toml'; 'scenes' = 'scenes' }
    Fetch = @(@{ File = 'tool.exe'; Url = 'https://example.org/tool.exe'; Size = 1234; Sha256 = '…' })
    Update = @{ Release = 'https://api.github.com/repos/example/example/releases/latest'; File = 'example-windows-{version}.zip'; Hours = 3, 5 }
    WaitS = 60
    BeforeStop = { param($App) Invoke-RestMethod (Get-Address $App '/api/stop') -Method Post -TimeoutSec 3 }
    Prepare = { param($App) Write-InstallLog $App 'the files are there and the tasks are not' }
    Works = { param($App, $Status) if ($Status.state -ne 'on') { "state $($Status.state)" } }
}
```

- **Programs** run as tasks of the desktop user, without the rights of an administrator, at the logon and again within a minute when they are gone; with `Always = $false` only at the logon. They lie in `app\<version>`, or with `Place` at one path in every version. Before they are killed they get `GraceS` seconds to end by themselves after `BeforeStop`, and one with `End` is started once more with these words as its user. One that `Stays` goes on during an update, and its next start is the new version. `Listens` opens the firewall for it, to those addresses.
- **Others** are programs in the bundle, or of what is fetched, that people start by themselves. An installation leaves them running, and their version folder stays as long. Going back by hand to a version installed with 0.29.0 still ends them. Whatever else runs out of the application's folder is ended, and the log has its name.
- **Folders** are what the programs write: `Users` is every user of the computer, `User` only the one of the desktop, and nobody else reads there. Where the programs lie only administrators write.
- **Files** come with a version and belong to people afterwards. One that nobody has changed follows the versions; one that somebody has changed stays, and the new one lies beside it as `<name>.new`, with the same rights. One that somebody has deleted comes again.
- **Fetch** gets a file from elsewhere into `fetched`, once, and only if it is exactly that one.
- **It works** when `http://127.0.0.1:<port>/api/status` says this `version`, and `Works` gives nothing; what it gives is the reason in the log. When that does not come in `WaitS` seconds, the version before is put back. What `BeforeStop` has given back, of the version that ran until then, is there as `$App.Before`, for the new version and for the one that is put back: so `Works` can refuse one that does less than before. It is `$null` at the first installation, and when nothing ran or answered, so ask for that first. Give back one table, such as `@{ missing = @('reverb') }`: PowerShell makes `$null` of a bare list that is empty. The `Works` of an older version reads what the `BeforeStop` of a newer one gives, so a field that was there once stays, and one that may be missing is asked for with `ContainsKey`. When the one before does less now, too, and its `Works` looks at that, the cause lies elsewhere, and the new version is not skipped.
- **Update** looks every hour for a newer release, and installs it in these hours after it has checked its `SHA256SUMS`. A version that did not work here, or from which somebody has gone back by hand, is not taken again (`skip.txt`); a file `update.off` turns it off.

`install.ps1` in the unpacked bundle, as administrator, installs; the one in `app\<version>` goes back to that version, when it was installed by this part; `uninstall.ps1` takes everything away but the folder. What was done is in `logs\install.log`. An application that had an installer of its own keeps its folder when that has the same form (`app\<version>`, `current.txt`); old tasks under the same path (`\<Name>\`) go by themselves. Those under another one have to go before, or they start the old program again; old firewall rules are for `Prepare`.

The letters are Inter and JetBrains Mono, under the [SIL Open Font License](crates/wstack-look/fonts).

What changed is in [CHANGELOG.md](CHANGELOG.md). [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you like.

Notifications to a phone whose page is closed. The application keeps its devices and decides what is news:

```rust
// Made once. Whoever has a key already takes `Key::read`: with another one every device is lost.
let push = Push::new(Key::open(&data.join("push.key"))?, "https://page.example.org")?;

// Its three routes, behind its login: the key, a device to keep, an address to forget.
push.public();
push.knows(&device)?; // before it is kept: the server will send there

let note = Note { open: Some("/#/clip-7".into()), ..Note::new("A new clip", "It can be looked at now.") };
match push.send(&device, &note).await {
    Sent::Sent => {}
    Sent::Gone => devices.forget(&device.endpoint),
    Sent::Later(after) => again(after),
    Sent::Refused(why) => tracing::error!("{why}"),
}
```

The page has `wstack_push::page::Bell`, which takes the three routes as functions and is a signal and a press; the words are the application's. The server gives `wstack_push::WORKER` at `/wstack-push.js` as `text/javascript`, and the application's own `sw.js`, at its root, takes it:

```js
self.wstackPush = { name: 'Example', icon: '/icon-192.png', start: '/' };
importScripts('/wstack-push.js');
```

Both files have to be asked for anew each time (`Cache-Control: no-cache`, as `wstack-page` gives `sw.js`). A browser asks for the worker without what stands on the way in: behind Cloudflare Access both files need the login's cookie, which they get on the page's own address. An iPhone gives notifications only to a page on its home screen, and for that the page needs a manifest with `"display": "standalone"`. In a test `push.also("http://127.0.0.1:4000")` allows the test itself as a service, and `Phone` of the feature `phone` reads what arrives there.
