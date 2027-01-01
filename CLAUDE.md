# wstack

Shared Rust parts around a web page, for all applications of the owner. An application takes a part by a git tag, as it does with `dstack`, and keeps only what is its own.

## What the owner decided (25.12.2026, zbynekdrlik/airuleset#1568)

- The stacks are cut by subject, not by backend and frontend. A part here has its server half and its browser half together, in one version, because with WASM the two are tied closely.
- Belongs here: HTTPS under a public name, login, listening in the browser, look and controls (faders, knobs, meters), the tray icon, and installing on Windows (airuleset, 1.1.2027, #80). Installing on Linux does not: a systemd unit is short, and the applications differ there.
- Does not belong here: what happens to sound (`astack`), Dante and sample-rate conversion (`dstack`), video (`vstack`, `nstack`). wstack depends on none of them: a control draws the numbers it is given. One exception, decided by airuleset in #34: the half of `wstack-view` at the graphics card takes `card-share` and `card-encode` of `vstack` by a tag, so that everything on the way of a live picture into a page is of one version.
- A part comes here when a second project needs it, with its tests. It has moved when each application has deleted its own copy; until then its ticket stays open.
- The repository is public.

## How parts are kept

- No part knows an application: no names, addresses or rules of one.
- Whoever takes one part does not get the others with it.
- Applications change over at their own next work on that part, so a released version stays usable and a breaking change says in its notes what to do.
- Look and controls need the same Leptos in every application: 0.8. fohmixer, iemmixer, songplayer, shading and restreamer were still on 0.7 on 25.12.2026. HTTPS and login do not wait for that.
- Parts are seen by people only inside an application, so each part with a picture has a small page here that its browser tests open.
- CI has no graphics card. Before a release that touches the program at the card of `wstack-view`, `scripts/card.sh` runs its tests here on this machine's own.

The stack and the other shared parts are in `~/.claude/rules/house-stack.md`.

## Tickets in other projects

This account can write tickets in every project it has a peer link with (`peers` lists them). When a part is ready, each project that has a copy gets a ticket: take the part, delete the copy. For a project without a link ask airuleset.
