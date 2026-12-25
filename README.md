# wstack

Shared Rust parts around a web page: HTTPS, login, listening in the browser, look and controls.

An application takes a part by a tag, and of the part only the half that it needs:

```toml
# the server
wstack-https = { git = "https://github.com/zbynekdrlik/wstack", tag = "v0.1.0", features = ["serve"] }
# the page, compiled to WebAssembly
wstack-https = { git = "https://github.com/zbynekdrlik/wstack", tag = "v0.1.0" }
```

| Part | Without a feature | Features |
|---|---|---|
| `wstack-https` | `Https`, how it stands with the public name | `serve`: listens, gets the certificate from Let's Encrypt by a record at Cloudflare, renews it |
| `wstack-listen` | the rules of when a page plays, connects and gives up | `encode` (server): an Opus packet of 20 ms of sound; `play` (page): the player with its volume and limiter |
| `wstack-login` | what the two halves say to each other | `serve`: the PINs, the logins, and a guard that makes guessing slow; `page`: logs in and out, and asks who is in |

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

The login is a router beside the application's own, and a `Door` that says whose request it is:

```rust
let login = Arc::new(wstack_login::Login::open(&data.join("login"), None)?);
login.pins().set("everybody", "1234")?;
let door = wstack_login::Door::new(login, "example", |_| vec!["everybody".into()]);
let router = router.merge(door.routes());
// In a handler: door.who(&headers), and door.socket(&headers) for a WebSocket.
```

The form is the application's: [pages/login](pages/login/src/main.rs).

What changed is in [CHANGELOG.md](CHANGELOG.md). [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you like.
