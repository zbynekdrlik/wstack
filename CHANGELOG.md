# Changes

What an application has to do is said with each breaking change.

## 0.1.0

- `wstack-listen`: listening to a sound of a program in a browser, from smixer's `web-listen`. New against that: no feature is on by default; `play::start()` takes no address, because `limiter.js` comes with the player and the page copies nothing (its address changes with each version, so an open page must load itself anew after an update); `frames` stays with whoever makes the sound, since converting a sample rate is `dstack-resample`'s.
- `wstack-https`: a page over HTTPS under its public name, from wall-songs' `ws-https`. New against that: `Site` says the name, the address, the application and what to do without a token; `Store::new` takes the folder itself; the key of the AI stays in the application, which seals it with `sealed`; `is_public` tells whether a name from a configuration can have a certificate; `Https` is there without a feature, for the page.
