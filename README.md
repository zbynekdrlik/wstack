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

What changed is in [CHANGELOG.md](CHANGELOG.md). [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), as you like.
