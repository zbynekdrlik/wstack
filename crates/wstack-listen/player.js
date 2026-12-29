// Plays Opus packets of 20 ms (48 kHz, stereo) as they come: decoded by the
// browser (WebCodecs), put one behind the other with a store of 80 to 500 ms in
// front of them, through the volume and the limiter.
// When to play is decided in rules.rs.

const RATE = 48000;
const STORE_MIN_MS = 80;
const STORE_MAX_MS = 500;
// A longer pause between two packets is a hole: the store grows.
const HOLE_MS = 60;
// After so long without a hole it shrinks again, 1 ms with every packet.
const QUIET_MS = 10000;
// While the browser lets nothing sound, only the newest packets wait.
const WAITING = 5;
// How often a sound that the browser stopped is tried again by itself.
const RESUME_MS = 1000;
// So many failures of the decoder and nothing was ever heard: this browser has none, whatever it says.
const GIVE_UP = 25;
// What the packets are: OpusHead of two channels at 48 kHz (RFC 7845). A browser may do without it, and
// WebKit on Linux does not.
const HEAD = Uint8Array.of(...new TextEncoder().encode("OpusHead"), 1, 2, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 0);

// What the page is told of the player (play.rs).
const STARTS = 0;
const SOUNDS = 1;
const STOPPED = 2;
const FAULT = 3;
const NEVER = 4;

// Everything of one listening; null while there is none.
let now = null;
let gain = 1;

export function isSecure() {
  return window.isSecureContext;
}

export function canPlay() {
  return typeof AudioDecoder !== "undefined" && typeof AudioWorkletNode !== "undefined";
}

export function player() {
  if (!now) return STARTS;
  if (now.never) return NEVER;
  if (now.error) return FAULT;
  if (!now.limited) return STARTS;
  return now.context.state === "running" ? SOUNDS : STOPPED;
}

export function start(limiter) {
  stop();
  const context = new AudioContext({ sampleRate: RATE });
  const volume = context.createGain();
  volume.gain.value = gain;
  const it = {
    context,
    volume,
    decoder: null,
    // Whether the decoder is told what comes.
    head: false,
    // Of the decoder, since something was heard.
    failures: 0,
    never: false,
    limited: false,
    // When the next sound begins, in the context's time.
    next: 0,
    store: STORE_MIN_MS,
    arrived: 0,
    hole: 0,
    waiting: [],
    resumed: 0,
    // What was given to the browser and is not played yet.
    given: new Set(),
    packets: 0,
    played: 0,
    dropouts: 0,
    level: -150,
    error: null,
  };
  now = it;
  // The sound comes out through the limiter or not at all.
  context.audioWorklet
    .addModule(limiter)
    .then(() => {
      if (now !== it) return;
      const last = new AudioWorkletNode(context, "listen-limiter", { outputChannelCount: [2] });
      volume.connect(last).connect(context.destination);
      it.limited = true;
    })
    .catch((error) => fail(it, error));
  context.onstatechange = () => {
    if (now !== it || context.state !== "running") return;
    it.next = 0;
    for (const packet of it.waiting.splice(0)) tryToDecode(it, packet);
  };
  resume();
}

export function stop() {
  const it = now;
  now = null;
  if (!it) return;
  it.context.onstatechange = null;
  if (it.decoder && it.decoder.state !== "closed") it.decoder.close();
  // It only frees what is not heard any more.
  it.context.close().catch(() => {});
}

export function setGain(value) {
  gain = value;
  if (now) now.volume.gain.setValueAtTime(value, now.context.currentTime);
}

export function resume() {
  // Not from a finger the browser refuses, and the next one tries again.
  if (now && now.context.state !== "running") now.context.resume().catch(() => {});
}

export function feed(packet) {
  const it = now;
  if (!it) return;
  it.packets++;
  const time = performance.now();
  if (it.arrived > 0 && time - it.arrived > HOLE_MS) {
    it.store = Math.min(it.store + 40, STORE_MAX_MS);
    it.hole = time;
  } else if (time - it.hole > QUIET_MS) {
    it.store = Math.max(it.store - 1, STORE_MIN_MS);
  }
  it.arrived = time;
  if (it.context.state === "running") {
    tryToDecode(it, packet);
  } else {
    it.waiting = [...it.waiting, packet].slice(-WAITING);
    // After a call on the phone it may, and nobody touches the page.
    if (time - it.resumed > RESUME_MS) {
      it.resumed = time;
      resume();
    }
  }
}

function fail(it, error) {
  it.error = String(error);
  console.error("[listen]", error);
}

function undecoded(it, error) {
  it.failures++;
  // The first may only have wanted the other form, and a row of them is one fault.
  const first = it.played > 0 ? 1 : 2;
  if (it.failures === first) fail(it, error);
  else if (it.failures > first) it.error = String(error);
  // One that has played had it, and may have it again.
  if (it.played > 0) return;
  it.head = !it.head;
  it.never = it.failures >= GIVE_UP;
}

function decode(it, data) {
  if (!it.decoder || it.decoder.state === "closed") {
    it.decoder = new AudioDecoder({
      output: (sound) => {
        if (now === it) play(it, sound);
        sound.close();
      },
      error: (error) => undecoded(it, error),
    });
    const opus = { codec: "opus", sampleRate: RATE, numberOfChannels: 2 };
    it.decoder.configure(it.head ? { ...opus, description: HEAD } : opus);
  }
  const timestamp = it.packets * 20000;
  it.decoder.decode(new EncodedAudioChunk({ type: "key", timestamp, data }));
}

function tryToDecode(it, data) {
  if (it.never) return;
  try {
    decode(it, data);
  } catch (error) {
    undecoded(it, error);
  }
}

function play(it, sound) {
  const { context } = it;
  const buffer = context.createBuffer(sound.numberOfChannels, sound.numberOfFrames, sound.sampleRate);
  let peak = 0;
  for (let side = 0; side < sound.numberOfChannels; side++) {
    const to = buffer.getChannelData(side);
    sound.copyTo(to, { planeIndex: side, format: "f32-planar" });
    for (const x of to) peak = Math.max(peak, Math.abs(x));
  }
  it.level = peak > 1e-7 ? 20 * Math.log10(peak) : -150;
  const source = context.createBufferSource();
  source.buffer = buffer;
  source.connect(it.volume);
  const time = context.currentTime;
  const late = it.next <= time;
  if (late && it.played > 0) it.dropouts++;
  // Late, or too far ahead after many came at once: from now, with the store.
  if (late || it.next - time > STORE_MAX_MS / 1000) {
    // Else what still waits would sound at the same time.
    for (const old of it.given) old.stop();
    it.given.clear();
    it.next = time + it.store / 1000;
  }
  it.given.add(source);
  source.onended = () => it.given.delete(source);
  source.start(it.next);
  // The decoder goes on after what it could not read.
  if (it.limited) it.error = null;
  it.next += buffer.duration;
  it.played++;
  it.failures = 0;
}

export function stats() {
  if (!now) return null;
  const { context, packets, played, dropouts, store, level, limited, error, arrived, next } = now;
  return {
    running: context.state === "running",
    limited,
    packets,
    played,
    dropouts,
    store,
    ahead: Math.max(0, next - context.currentTime) * 1000,
    since: arrived > 0 ? performance.now() - arrived : null,
    level,
    gain,
    error,
  };
}

// For the tests in a browser, and for whoever looks for a fault. Applications' tests read it too.
window.__listen = stats;
