# Changes

What an application has to do is said with each breaking change.

## 0.41.0

- `wstack-mixer`: a device says in a word what it does now, in `DeviceNow::does` (#111). Older surfaces and mixers understand the new ones. What to do: whoever writes out a `DeviceNow` field by field adds `does: None` or `..DeviceNow::default()`. Others have nothing to do.

## 0.40.0

- `wstack-state`: `Remote::start_at` connects a page to a door that is not at `/api/v1`, for a server with several states and a door for each (#109). The description of a nested door and its `docs` lead to that door. Nothing to do.

## 0.39.0

- `wstack-mixer`: who began to listen to a place could hear the end of the count that was made for somebody before (#107). `Taps::sound` is a map now: it gives with each place the number of the wish with which it began to be wanted, and a `Block` has to say it as `wish`. What to do: a mixer that sends sound keeps that number with the place, hands it along to where the blocks are made, and puts it into each block; numbers of its own for the same purpose can go. It is not to put the newest number into a block that was made before. `false` from `Desk::sound` can mean now that only this number is over, so whoever stops a place for it must not stop a newer one. The number stays over a new list, and no new `Job::Wanted` comes then: it is not to be lost with the strips, and a mixer whose count begins anew with a list leaves out by itself what it made before. A mixer that sends no sound and surfaces have nothing to do, and older surfaces understand the new mixer.

## 0.38.0

- `wstack-keep`: `Keep::of_version_that` takes a check of the application: a file that reads and does not fit is passed by like one that does not read, and the next one is looked at (#105). Whoever checks the state after `Keep::of_version` and ends when it does not fit should take it; what it should refuse is in the README.
- `wstack-keep`: with `Keep::of_version`, whoever deleted a file that was passed by while the program ran stopped every write until the next start. Others have nothing to do.

## 0.37.0

- `wstack-keep`: `Keep::of_version` has a file for each version of an application, so after an update that is taken back the version before finds its settings (#103). Whoever installs with `wstack-install` should take it instead of `Keep::open`, before the first release that changes the form of its state; the file there is now is read as before. Going back from the first version that does so gives the settings from before the update, because the one before looks only at the one file. Others have nothing to do.

## 0.36.0

- `wstack-install`: what `BeforeStop` gives back is there for `Works` as `$App.Before`, for the new version and for the one that is put back. An application that noted it on `$App` by itself lost it on the way back: the log said "works again" and a good version was skipped for ever, when the cause lay outside of both (#101). Such an application gives it back from `BeforeStop` now and looks at `$App.Before`, which is `$null` when there was nothing to ask; what it has to give back is in the README. The way back from the first version that does so still compares nothing, because the one before does not look at it. Others have nothing to do.

## 0.35.0

- `wstack-push`: a loss of power right after the first start could take the new key, and with it each device that was turned on in between. `Key::open` returns now only when the key and its folder are on the disk (#98). Whoever does that after it can leave it out.
- `wstack-keep`: `create` makes a file that is not there, whole and with its folder, and only one of several programs makes it. Nothing to do.

## 0.34.0

- `wstack-mixer`: a surface plays sound into a strip (#95). A strip that takes it says so in `can.play`, a surface that is a program does it with `Surface::play`, and a mixer gets a `Job::Play`. What to do: a mixer that looks at each `Job` has one more, and a `Can` or a `Now` that is written out with all its fields has `play: None`. A mixer that has no such strip never gets that job, so an arm that drops it is enough. Older surfaces and mixers understand the newer ones.
- `wstack-mixer`: `Keys::may` says what a request may do, for the routes that a mixer has beside `/api/v1` (#96). Nothing to do.

## 0.33.0

- `wstack-push` is new: notifications to a phone or a browser whose page is closed, out of iemmixer and spinbike (#92). `serve` has the key, the check of a device and the sending, `page` the switch of a device and Android's offer to install the page, and the service worker is a file that an application takes into its own. Nothing to do for the other parts.
- Whoever has notifications already keeps its key (`Key::read` takes it) and its devices. What to look after:
  - A `Device` is as the browser writes it, with `p256dh` and `auth` under `keys`. Rows that have them beside the address are to be turned into that.
  - The own listeners for `push` and `notificationclick` go out of `sw.js`, or everything is shown twice.
  - A phone whose page stayed closed may read the first message with its old worker, which does not know `text` and `open`. It gets the new one after that.
  - A press leads the open page to the address also when it is there already. One without `#` is then loaded anew.
- `wstack-listen` and `wstack-view`: while somebody listens, each picture is shown when its sound is heard (#94). The server gives each packet its time (`timed`), the page plays it with `play::feed_timed`, and `Player::follows(play::heard)` lets the picture wait. Whoever does not call these has everything as before. Nothing to do.

## 0.32.0

- `wstack-mixer` is new: what a surface and a mixer say to each other (#88). The mixer gives the list of its strips with what each can do; a surface writes steps of several values and ramps, and gets levels and sound as it wants them. `serve` is for a mixer, `follow` for a surface that is a program, and the messages alone also for a page. Nothing to do for the other parts.
- `wstack-state`: a large state with many changes a second can say in `State::take` how a change goes into its own fields, and whoever reads many messages at once looks at `Follower::state` after the last one. Nothing to do.
- `wstack-keep` is new: an application's state in a file that a crash or a loss of power does not take (#89). It says when it is time to write, puts aside what it cannot read, and never takes a file that cannot be read for none.
- `wstack-log` is new: a program's log, out of smixer and wall-songs (#91). A file for each day, 30 of them, or the console; no thread waits for the disk, and a panic is in the file before the program ends.
- `wstack-login`, `wstack-https`: their files are written by `wstack-keep`. On Windows a file that another program holds for a moment is waited for, up to half a second. What root writes into the folder of another user belongs to that user, now also certificate, key and token. Nothing to do.
- `wstack-state`, `wstack-mixer`: each answer comes 40 ms late when the application listens by itself with `axum::serve` and leaves its connections as they are. Give them `set_nodelay(true)` (README). Nothing to do with `wstack_https::serve`.

## 0.31.0

- `wstack-https`: several programs of one computer have their pages at the same port, each under its own name and with its own certificate (#86). `serve` does it by itself, as soon as each of them has this version; whoever listens by themselves takes `Shared` (README). A port that is taken is tried again every 5 s and no more every minute. Once programs share the port, a public name that none of them has is refused. Look at a tunnel that leads to port 443 of a computer with several programs: it has to ask for the name of its page, not for `localhost` or an address. When the future of `serve` is dropped, its open connections end now too, except WebSockets. Otherwise nothing to do.

## 0.30.1

- `wstack-install`: a `<name>.new` that an installation lays beside a changed file has the rights that `Folders` gives the file. A program that saves its settings through that name could not save them after an update (#84). Who gave the right in `Prepare` can take that out.

## 0.30.0

- `wstack-install`: `Others` in `app.ps1` names programs that people start by themselves, such as a recorder; an installation, an update and the way back leave them running (#82). A new version is copied while the one before still works, so the application is away only for seconds. Nothing to do.

## 0.29.0

- `wstack-install` is new: it installs an application on Windows, out of wall-songs and smixer. A folder for each version, tasks that bring the programs back, the firewall, rights, the way back when a version does not work, files that belong to people afterwards, and the update from a release. The application describes itself in one file (README). Nothing to do for the other parts.

## 0.28.1

- `wstack-state`: the page is back within seconds after a server that was away for minutes. Chromium holds new WebSockets back by up to 5 s after several have failed, and the page gave each up after 3 s, so it could stay away for half a minute more. It waits 8 s for the opening now; that it is away it says after 3 s, as before. A `get`, `put` or `ask` whose future is dropped ends its request at once. Nothing to do.

## 0.28.0

- `wstack-view`: `Player` keeps the screen of the computer on while pictures come and the page is seen, and for a minute after the last one. Before, a page that was only watched went dark after the computer's own time. A browser that cannot do it, or refuses, does as before and writes nothing; only a page whose own `Permissions-Policy` forbids `screen-wake-lock` gets a line of Chromium in the console each minute. Nothing to do; a time that was switched off on the computer for this can be put back.

## 0.27.0

- `wstack-look`: the sizes of text and the corners have names, as the colours have: `--text-tiny`, `-note`, `-base`, `-read`, `-head` and `-big`, `--round-mark`, `-key`, `-panel` and `-sheet` (README). They are in `PAGE` too. The parts take them, and so look a little different: the letters of a `ws-button` have 14 px (13.5), the small words of a row 13 (12.5), the head of a dialog 18 (17), the name of a `Turn` 14 (15), the signs of a `Stepper` 18 (20). Corners moved by 1 or 2 px, that of the box around a `Fader`, seen only with the focus, by 3. Heights stayed. Nothing to do, unless the application has a variable of such a name: its value is then used by our parts too.

## 0.26.0

- `wstack-state`: `page::ask(path)` asks the server without ever loading the page anew, and tells `Silent::SignedOut` from `Silent::Nothing`. It is for a page that asks by itself again and again; `get` and `put` stay as they were. Nothing to do.

## 0.25.0

- `wstack-look`: a message may have a key, `Said::new(…).with_key("Späť", move || undo())`, and may stay until it is pressed or something else is said, `Said::new(…).staying()`. `Message` takes `key_attrs`, attributes for the key. **Breaking** only for whoever compares two `Said`, or writes one or takes it apart by its fields: it holds a function now and has no `PartialEq`. Make it with `Said::new`, and compare `words` and `how`. Others have nothing to do.

## 0.24.2

- `wstack-page` knows `.mp3`: with `nosniff` a browser does not play a sound whose kind it is not told. Nothing to do.

## 0.24.1

- `wstack-login`: `page::who`, `enter` and `leave` end after ten seconds without an answer, as if there was no server, and at once when their future is dropped. Before, a login that hung locked the keys of `PinPage` without a word, and Chromium kept each new question back for about 20 s while an old one was open. Nothing to do; a limit of the application's own can go.
- `wstack-look`: the typed value of `Turn` and `Stepper` is no panic any more when it goes away with the focus in it, and what was typed only in part is not set then. Nothing to do.

## 0.24.0

- `wstack-tray`: `Application` is new, the icon of an application of the rig that says at `/api/status` how it is. It has the words, the point in the corner of the picture and the menu that vswitcher has, in Slovak; the application gives its name, the server, the address of its page and its picture. Who has words and a menu of its own goes on with `Tray`. Nothing to do.

## 0.23.0

- `wstack-page` is new: it gives a browser the page that Trunk built and the program carries, out of vswitcher and streamer. A file with Trunk's sum in its name is kept for ever, also when the sum has fewer than 16 digits; the others have an `ETag`, so they come again only when they changed. Its loader says when the program of the page did not come or cannot start.
- `wstack-listen`, **breaking**: `Listen::packet` gives what is to be done, as the others do: `let acts = rules.packet(play::player());`, and then do them. `Player::Never` and `Phase::NotPlayable` are new: the browser said that it plays Opus and cannot, and the key goes dark. Before, it was tried with each packet and nobody was told (#63).
- `wstack-listen`: a browser that has to be told what Opus it gets is told so when it fails without; WebKit on Linux plays now. A decoder that fails again and again is written down once.
- `wstack-view`: a browser that promises the stream and fails on every picture has `Why::NotThisCodec` after six times, where it stayed at `Why::Starting`. It is tried again every five seconds, and the picture comes when it works. The hardware decoder and the software one take turns: before, two failures of the hardware one left the page with the software one for ever, which for H.265 a browser often does not have. Nothing to do.

## 0.22.1

- `wstack-state`: the server says that it closes a connection, and reads without doing it what still
  comes. Before, the connection broke when the client had sent more meanwhile, and on Windows the
  client could lose the last message, such as the refusal of its command (#60). Nothing to do.

## 0.22.0

- `wstack-state`: the feature `page`, a page's end of the connection for Leptos 0.8, out of vswitcher. `Remote` has the state and whether it may be old, sends commands and tells what came of them, comes back by itself, and loads the page anew after an update of the server.
- `wstack-view`: `Player::of` draws one picture into several canvases, each with an `Area` of it. `Player::new` is as before. Nothing to do.

## 0.21.0

- `wstack-look`: `PAGE`, the colours of both themes and what the page itself looks like, for a page that a server writes as plain HTML. It needs no feature. Nothing to do.

## 0.20.0

- `wstack-state`: the owner of the state hears with each command which client sent it: `Request::Command` has `client`, the name from `hello` or `x-client`, or `None`. It proves nothing and is for a guard against mistakes, such as a tool that may not do what a person may. `Door::run` passes it on; an application's own command goes with `Link::command`, and one of a client with `Link::command_of`. What to do: take the field in the owner's `match`, or `..`, and install the server and the owner together.
- `wstack-state`: a thing that a client tells and that cannot be read is answered with what is wrong with it, and one of the door's own messages is never taken for it. The description of the messages keeps two types of the same name apart, and has no command where the application has none. `/api/v1` and `/api/v1/` are answered in the door's shape, whatever routes the page has, and an application may have an address like `/api/v1/{name}`. A name in `x-client` may have any letters. Nothing to do.

## 0.19.1

- `wstack-tray` on Linux: a new picture is there at once also while there is no bar. In 0.18.1 and 0.19.0 GTK could draw the sign for a missing picture after a quick change, until the next one. What to do: take this tag in place of those two.
- `wstack-tray` on Linux: a picture that cannot be written, such as on a full disk, leaves no file.

## 0.19.0

- `wstack-state`, new: the door to an application's state, from vswitcher. Whoever connects gets the whole state, then every change, and sends commands on the same connection; the types are the application's. With it come the way from the server to the owner of the state (in one program, or at a socket between two), the check that a page comes from the machine it talks to, failures of one shape, and the description of the API. What to do in vswitcher: name its types in `wstack_state::Api`, delete its copy, and install the server and the engine together, because the lines at the socket between them are others. For its clients nothing changes.

## 0.18.1

- `wstack-tray` on Linux: a new picture costs the same after a week as in the first minute. Each one had a folder of its own, and GTK, which draws the icon while there is no bar, looked for every picture in all folders that it was ever given: an icon that changed every few seconds took a whole core after a day. The pictures have one folder now, each different one is written once and is named again when it comes back, and the last 100 are kept. Nothing to do but take the tag.

## 0.18.0

- `wstack-look`: `Dialog` takes a signal for `beside`, so a press beside it may close it only while nothing is written in it. `beside=true` is as before.
- `wstack-look`: attributes of the application for what the parts draw themselves: `cross` for the cross of a `Dialog`, `button_attrs` for the button of a `Menu`, such as a `data-role`, a `title` or a state.
- `wstack-look`: `ws-main` and `ws-bad` together are the key of a question that cannot be taken back: filled in red, and in a `ws-foot` it stays where it stands. A `ws-bad` alone is at the far end as before. What to do in a question before something is deleted: put that key last, with both classes, and delete the application's own rules for it.
- `wstack-look`: a phone on its side (a finger, and at most 500 px high) has buttons, switches and rows as big as upright. What to do: delete the application's own sizes for it, and look at the pages there, because they need more room.

## 0.17.0

- `wstack-look`: what lies over a page, as components: `Dialog` (also a question before something is deleted, a list to choose from, and with `sheet` a sheet from the lower edge of a phone), `Menu` under a button, and `Message`, which says how something went and goes by itself. The focus goes into a dialog, stays there and comes back; Escape closes the topmost alone; it stands above the keyboard of a phone. What to do: take them in place of the application's own and of the browser's `confirm` and `alert`.
- `wstack-look`: more classes on the application's own elements: `ws-main` and `ws-bad` for a `ws-button`, `ws-two` for a row with a second line, `ws-named`, `ws-tick`, `ws-select` and `ws-foot` for a form, a `<textarea>` as a `ws-field`, `ws-tabs` for the bar of a phone, `ws-panel` for a list of the application's own over the page: [pages/parts](pages/parts/src/main.rs).
- `wstack-look`: four names more: `--said-ok`, `--said-bad`, `--lifted` and `--behind`. An application that has a variable of such a name keeps its own value. Nothing else to do.

## 0.16.0

- `wstack-look`: the approved turquoise is the look of a page that names no theme, so there is one turquoise in place of two. The tones are a little different, the letters are Inter in place of Barlow and Barlow Condensed, with a space that is seen after "ď", and the page's text has the weight 400 in place of 600. A key (`ws-key`) has letters of 14 px and weight 600. `data-ws-theme="turquoise"` says the same as no attribute; `blue` is as before. What to do in an application that wears the look: go through the pages on a computer and on a phone, because Inter is wider than Barlow Condensed and what was narrow may not fit; delete the application's own files of Barlow and its own tones where they repeat ours; and change its tests that name the old letters or colours.
- `wstack-look`: the features `barlow` and `inter` are one, `letters`, on by default: Inter, and JetBrains Mono for numbers, 90 kB. What to do: take `inter` or `barlow` out of `features`. `default-features = false, features = ["page"]` is as before.

## 0.15.0

- `wstack-look`: the letters of the look without a theme (Barlow, Barlow Condensed and JetBrains Mono, 104 kB in the page's program) are a feature, `barlow`, on by default. Nothing to do for an application that wears that look, unless it already takes the crate with `default-features = false`: then it names `barlow` too. What to do for a page in a theme, or with letters of its own: `default-features = false, features = ["page"]`, or `["inter"]` for the letters of the themes.

## 0.14.0

- `wstack-look`: two themes, chosen by an attribute of `<html>`: `data-ws-theme="blue"` and `"turquoise"`. They are the look that the owner approved for presenter. Without the attribute a page looks as before, so nothing to do for an application that wants no theme. What to do for one: write the attribute in `index.html`, take the feature `inter`, which brings their letters (60 kB), and give the application's own colours the names of ours. Those that it sets on `:root` count in every theme.
- `wstack-look`: names for a page for reading and editing, in every look: `--on-accent` (text on the accent), `--chosen` (the chosen row), `--field` (a text being edited), `--link`, `--live` (only what is on the screens), `--warn`, `--ok`, and `--weight` of the page's letters. The colours of a fader's cap and of a careful key have names too: `--cap`, `--cap-line`, `--cap-mark`, `--on-mute`. An application that has a variable of such a name keeps its own value.
- `wstack-look`: four parts as classes on the application's own elements: `ws-button` (with `ws-quiet` or `ws-icon`), `ws-modes`, `ws-row` and `ws-field`. What is on is read from `aria-pressed` and `aria-current`: [pages/parts](pages/parts/src/main.rs).

## 0.13.1

- `wstack-tray` on Windows: the menu is sharp on a scaled display, from Windows 10 1703 on. Before, Windows drew it small and stretched it. Only the icon's window and its menu know about scaling, so the application's own windows on the same thread are as before. What an application may delete: a manifest that is there for the menu's sake alone. It needs Windows 10 1607 or newer to start at all.
- `wstack-tray` on Windows: `Place` is in the display's real pixels, also in an application that knows nothing of scaling. What to do there: make the window that is put beside the icon in the context `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`, as dtray does.
- `wstack-tray` on Windows: the menu is dark where the user has chosen dark programs, from Windows 10 1809 on. A new choice counts from the next time it opens. Windows knows this only for a whole program, so once the menu has been open, other classic menus of the program follow the user's choice too, also where the application had forced one colour.

## 0.13.0

- `wstack-view`: when the card has one encoder left, the whole stream gets it. The one in fewer bits lets go of it while the whole one is refused and somebody watches it, and its pages get the whole one with pictures left out. Before, whichever came first had it, and the pages on a good line could stay without a picture. Nothing to do for an application, and the program at the card is as before.
- `wstack-look`: `PinPage` brings our look and takes it away again when it goes. What to do in an application with a look of its own: do not call `look()` for its sake, and delete what took our sheet off. Where `look()` is called all is as before.
- `wstack-look`: a browser that makes no style sheets (Safari before 16.4) has the look too, in `<style>` elements. A content security policy has to allow them there, with `style-src 'unsafe-inline'`.
- `wstack-look`: `PinPage` gives each key an attribute of the application, from a function `mark`. Where an application writes down what is pressed, all digits get the same value, or it writes down the PIN: [pages/login](pages/login/src/main.rs).

## 0.12.0

- `wstack-view`: a page on a narrow line keeps its picture when the program cannot make the stream in fewer bits, such as when the driver gives no more encoders. It gets the whole stream with pictures left out, and the smaller one is tried again after a minute. Before, it had no picture for as long as that was so. Nothing to do for an application.
- `wstack-view`: `card::run` tells systemd when it is ready, and that it works, for as long as neither a thread nor the encoder is stuck. What to do: `Type=notify` and `WatchdogSec=30` in the program's unit, beside `Restart=always`. Without them all is as before, and a driver that hangs leaves the page without a picture until somebody restarts the program.
- The messages are those of 0.11.0: program, server and page may change over one after another.

## 0.11.0

- New: `wstack-view`, a picture that a program has on the graphics card, live in a page, out of shading 1.3.0. How old the picture is that somebody sees is measured all the time and told. New against shading's: the share, the sockets with their group, the bit rates, the codec and the address of the WebSocket are settings; a page that nobody sees for ten seconds lets go of the picture, so that the card does not encode for it; a page whose WebSocket is refused knows whether nobody is logged in or no picture is there; `View::only_while` is an application's own switch; the words are the application's, from `Why`. What to do in shading: the messages without the raw previews are the same bytes, so its program, its server and an open page may change over one after another; the raw previews stay its own, and `card::Gpu` is public for them.

## 0.10.1

- Only a test of `wstack-tray` is different. Nothing to do for an application.

## 0.10.0

- `wstack-look`: `page::PinPage` is the whole page on which somebody logs in with a PIN: a keypad for a finger, the keys of a keyboard, and the same look on a PC, a tablet and a phone. With `digits=4` a PIN is tried with its last digit; without, there is a key ENTER. What to do: `<PinPage name="…" version="…" digits=4 enter=move |pin| async move { page::enter(None, &pin).await.refused() } />` in place of the application's own page, which goes.
- `wstack-login`: `Tried::refused` has the words of each answer, and how long somebody has to wait.
- `wstack-look`: `Pad` is what is typed on such a keypad, for a page without Leptos 0.8.

## 0.9.2

- `wstack-tray`: after a menu was open on Windows, the icon shows at once how the application is now. Since 0.9.0 it first went through every state of that time. Nothing to do for an application.

## 0.9.1

- `wstack-tray`: on Windows a polite close of the icon, such as by `taskkill` without `/F`, is `Ended::ByProgram` and no error.
- `wstack-tray`: the log says when Windows refuses the icon, also the first time at sign-in, when it is there, and when the bar is new.
- `wstack-tray`: `copy` logs the number of letters and no longer the text. Nothing to do for an application.

## 0.9.0

- Breaking, `wstack-tray`: the menu is part of `Shown` and may change with every answer of `look`: texts, check marks (`Line::Marked`), what a line does, lines and whole submenus (`Line::More`) that come and go. An open menu stays open while its lines remain. What to do:
  - `Shown { picture, line }` becomes `Shown { picture, over, menu }`: `over` is the text over the icon, and the first line of `menu` is `Line::Text(line)`, with a `Line::Gap` after it.
  - Each `.line(text, does)` becomes `Line::Does(text, Do::Something)` with an enum of the application, `.gap()` becomes `Line::Gap`, and `.end(text)` a line whose word ends the icon.
  - `.click(Do::Something)` takes such a word too, and `.run(look, does)` is given one function that does them all and answers `ControlFlow::Break(())` to end.
  - `Ended::ByProgram` is new: `end` from another program is no longer `ByHand`.
- `wstack-tray`: `Tray::drive` is for an application whose state lives on the icon's thread. On Windows an icon without a menu tells of each click with its button and the place of the icon, and `Tray::before` sees the messages of that thread first, for dialogs of the application.
- `wstack-tray`: `Picture::rgba` takes finished pixels with alpha.
- `wstack-tray`: an icon that Windows refuses at sign-in is tried again every two seconds, also when nothing changes.
- `wstack-https`: `sign` has Let's Encrypt sign the request of another computer, which keeps its key. For an application that has the token of Cloudflare and gives out certificates.
- `wstack-https`: each change is tried against Pebble, the authority that Let's Encrypt has for tests.

## 0.8.0

- `wstack-https`: `Store::for_old_devices` is for a page that has to open on an iPad with iOS 12 too, which knows no newer root of Let's Encrypt than ISRG Root X1. A new certificate that does not lead there waits, and the one before is shown until an hour before its end. `Https::error` says so. Only who calls it has it.
- `wstack-https`: a certificate is renewed when Let's Encrypt suggests it (ARI), which is at once when it is about to be revoked, and else with a third of its life left. For 90 days that is a month, as before; for the shorter ones that are announced it is less often than until now. Nothing to do for an application.

## 0.7.0

- Breaking, `wstack-login`: `Door::over` takes the name that `who` answered when the WebSocket was opened, `door.over(&headers, &name)`. Until now a socket went on after its own login had ended, when the browser had a second one that was still good: that of HTTPS and a plain one. An application with a way of its own around this can delete it.
- `wstack-login`: the lines of the log that anybody can cause who reaches the page, such as "has to wait before the next PIN", come at most once a minute, with the number left out before in `left_out`. A test that counts them has to change. A wrong PIN is still told each time.

## 0.6.2

- `wstack-listen`: the limiter of `play` makes nothing in the memory for a sample, where it made about 300 bytes, and takes about a sixth of the time. Every sample comes out as before. Nothing to do for an application.

## 0.6.1

- `wstack-look`: a drag against the end of a fader's way sends nothing. Until now a value that lies further out was set to that end: one at -35 dB on a fader from -20 dB got 15 dB louder by a drag down.
- `wstack-look`: the keys of a `Stepper` are called "Delay: less" and "Delay: more" and no longer "Delay -" and "Delay +", which many readers of a page read alike. A test that finds them by name has to change; a page in another language gives its own `less` and `more`.

## 0.6.0

- `wstack-look`: `Setting::decimals` keeps so many decimals of every value, such as a delay of 135.5 ms, where the unit alone rounds to whole ones from 100 on. `Unit::Lufs` is new. A typed minus may be the real one, U+2212. `Setting::along` is one press of a `Stepper`, whose field is 12 px wider.
- Breaking, `wstack-look`: whoever matches on every `Unit` has one more.
- `wstack-login`: an error about `pins.json` or `logins.json` says where it is and no longer what stands there, which could be a PIN. A logout takes the cookie out of the browser also when it cannot be written; it still answers 500 then. Nothing to do for an application.

## 0.5.0

- `wstack-listen`, new feature `send` for the server, out of fohmixer's and iemmixer's sessions: `newest` skips what a slow page has missed, `within` ends the session of one that takes nothing, and `Line` pings, says every second why there is no sound, or with an empty text only that it is there, ends the session of a page that is gone, and stops sending while much is still on its way in a tunnel.
- `wstack-listen`: `play::stats` tells how the playing goes, and `window.__listen()` has `ahead`, `since` and `gain` too. `rules::Listen::ended` is for an end that the server decides, `again` for another source without a press. `rules::SILENT_MS` is how long a page waits for a packet or a word of a server that uses `Line`, and `OPENING_MS` for the first one. A sound that the browser stopped is tried again every second, not only after a touch.
- `wstack-https`: an order is kept with its key, sealed, before its certificate is asked for, and the next attempt, also after a restart, fetches it. Until now an error in that moment lost the certificate, and each new attempt spent another of the five that Let's Encrypt gives in a week. A panic in an attempt is told and tried again, and one of the application's own `tell` no longer ends the keeping of the certificate. Nothing to do for an application.
- `wstack-tray`, on Linux: a bar gets the same `Id` at each start, so it can keep whether the icon is shown. `Tray::title` is the application's name for people, for a bar that shows one. A picture is given to the bar only when it is another one, a click that opens a page is in the log before the browser starts, and the old `glib` with RUSTSEC-2024-0429 is gone.
- Breaking, `wstack-listen`: `rules::Phase` has `Ended`, which a page has to put into words. The page of an application that takes `Line` has to be of this version too: `told` leaves an empty text alone.

## 0.4.0

- New: `wstack-look`, the look and the controls out of fohmixer's, iemmixer's and smixer's: a fader that several fingers move, a setting that is slid, stepped and typed, a careful key, and a level. With `page` they are drawn, for Leptos 0.8, and `look` brings the colours and the letters without a file to serve; without it there is the logic alone, for any Leptos: `finger`, `Scale`, `Setting`, `Held` and `Fall`.
- `wstack-login`: `Door::telling` gives the application every login, refusal and logout with the whole address and the headers, to write down. `pass` makes a login without a PIN that ends by itself after two hours at most, for the application's own checks of its live server; the server takes it when it was opened with `Login::passes` and the same key. `Login::check` tries a PIN behind the guard, for somebody who changes theirs.
- `wstack-login`: over HTTPS the cookie has a name of its own, `__Host-` and the application's, and is `Secure`; it counts before the plain one. Whoever is logged in stays so.
- Breaking, `wstack-login`: `Door::answer` takes the request's headers first. A `cookie` that an application reads or sets by its name itself, in a test for example, is now another one over HTTPS.

## 0.3.0

- New: `wstack-tray`, the icon beside the clock, on Windows and on Linux, from the ones of fohmixer, smixer, wall-songs, vswitcher and intercom. The application gives the picture, the line and what the menu does; the part keeps one icon in a session, has Windows show it after an update as the user chose, and ends the one of the version before (`end`). `end` finds the icon only in the session it is called in, and only one of this part: whoever installs calls it as the user, and ends the icon of the application's own copy once more in the old way. Also by themselves: `open`, `copy`, `ask`, `own_address`. On Linux it is GTK 0.19, so a window with `wry` in the same program needs 0.58.

## 0.2.0

- `wstack-login`: logging in with a PIN, out of fohmixer's, iemmixer's and smixer's. The application gives the names a PIN can belong to. Hashes made with the pepper of fohmixer or iemmixer, or without one as smixer's, stay valid; put them into `pins.json`, a name and its hash each. Signed tokens (JWT) are replaced by a cookie whose login is kept on the server and can be ended, so everybody logs in once more after the change. What is different from the copies: a login ends when it was not used for 90 days (7 days after it was made in fohmixer and iemmixer), and also on the device that changed its own PIN, which has to log in anew; a handler asks `Door::who`, which refuses requests from the page of somebody else, as a cookie needs it; whoever takes a person off a list removes their PIN too. An application that writes down who logged in calls `Login::enter` itself and answers with `Door::answer`.
- `wstack-https`: an application that listens in its own way, or under several names, takes the certificate alone, with `keep`, `ByName` and `config`. `Store::token_in` reads a token that somebody else keeps, such as a credential of systemd, and `Store::also` is the store of a further name; `Store::forget_token` takes a token away. A certificate that an application has already can be carried over with `Certificate::read` and `Store::keep_certificate`; until there is one, `Kept` ends the connection. `serve` and what it needs are as before.

## 0.1.0

- `wstack-listen`: listening to a sound of a program in a browser, from smixer's `web-listen`. New against that: no feature is on by default; `play::start()` takes no address, because `limiter.js` comes with the player and the page copies nothing (its address changes with each version, so an open page must load itself anew after an update); `frames` stays with whoever makes the sound, since converting a sample rate is `dstack-resample`'s.
- `wstack-https`: a page over HTTPS under its public name, from wall-songs' `ws-https`. New against that: `Site` says the name, the address, the application and what to do without a token; `Store::new` takes the folder itself; the key of the AI stays in the application, which seals it with `sealed`; `is_public` tells whether a name from a configuration can have a certificate; `Https` is there without a feature, for the page.
