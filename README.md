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

What changed is in [CHANGELOG.md](CHANGELOG.md). MIT or Apache-2.0, as you like.
