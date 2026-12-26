//! From the share to the socket. Nothing is taken or encoded while no server is connected.

#![allow(unsafe_code)] // Vulkan has no other way in

use std::convert::Infallible;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use card_encode::vulkan::{CardEncoder, EncodeDevice, EncodeError, Packets};
use card_encode::{FrameRate, Profile, Settings, Use};
use card_share::vulkan::{CardDevice, CardError, CardPictures, ash::vk};
use card_share::{Event, Reconnecting, ShareSpec};

use super::alive::Work;
use super::{Error, Gpu, Source, because};
use crate::message::{Codec, Message, PictureHead, State};
use crate::socket::{Client, Server};
use crate::unix_ns;

/// From a share that went, or cannot be taken, to the next attempt.
const AGAIN: Duration = Duration::from_millis(500);
/// How long the card may still draw a picture that was offered; after it the one before is taken.
const DRAWN_WITHIN: Duration = Duration::from_millis(15);
/// Key pictures are large: no more than two a second, however many viewers ask.
const KEY_PAUSE: Duration = Duration::from_millis(500);
const FAILED: &str = "the graphics card failed";

/// How the picture is encoded. Its size and format are the share's.
fn settings(source: &Source, rate: u32, share: &ShareSpec) -> Settings {
    Settings {
        profile: match source.codec {
            Codec::H264 => Profile::H264High,
            Codec::H265 => Profile::H265Main,
        },
        input: share.format,
        width: share.width,
        height: share.height,
        frame_rate: FrameRate {
            pictures: source.pictures,
            seconds: 1,
        },
        rate,
        highest_rate: rate,
        purpose: Use::Live,
    }
}

/// Serves the share on `socket` for good, in at most `rate` bits a second. An error is the card's, or
/// the socket's. A share that is not there is no error. `work` has begun, and is owed whenever this
/// does not wait for a server; `ready` is called when it listens.
pub(super) fn serve(
    gpu: &Gpu,
    source: &Source,
    socket: &Path,
    rate: u32,
    work: &Work,
    ready: impl FnOnce(),
) -> Result<Infallible, Error> {
    let card = gpu.card()?;
    // SAFETY: the device was made with what `Requirements` says, is never destroyed, and this is its
    // only `EncodeDevice`; nothing else in this program submits to its queues.
    let encoders = unsafe { EncodeDevice::new(&gpu.instance, gpu.physical, &gpu.device, 0) }
        .map_err(because("the graphics card cannot encode"))?;
    let server = Server::bind(socket, source.group)
        .map_err(because(format!("cannot listen at {}", socket.display())))?;
    tracing::info!(card = %gpu.name, share = source.share.as_str(), socket = %socket.display(), rate,
        "ready, waiting for the web server");
    ready();
    loop {
        work.done();
        let client = server.accept().map_err(because("the socket"))?;
        work.begin();
        tracing::info!("somebody watches");
        let watched = Watch {
            card: &card,
            encoders: &encoders,
            source,
            rate,
            client: &client,
            work,
        }
        .run()?;
        tracing::info!(pictures = watched, "nobody watches any more");
    }
}

/// One connection of the web server.
struct Watch<'a> {
    card: &'a CardDevice,
    encoders: &'a EncodeDevice,
    source: &'a Source,
    rate: u32,
    client: &'a Client,
    work: &'a Work,
}

impl Watch<'_> {
    /// Gives how many pictures were encoded.
    fn run(&self) -> Result<u64, Error> {
        let mut share = Reconnecting::new(self.source.share.clone(), AGAIN);
        let mut stream: Option<Stream> = None;
        let mut encoded = 0;
        // each reason is said once, not twice a second
        let mut said = None;
        while !self.client.gone() {
            self.work.goes_on();
            match share.wait(Duration::from_millis(100)) {
                Event::Connected => {
                    // the pictures of the connection before are gone
                    stream = None;
                    let Some(reader) = share.reader_mut() else {
                        continue;
                    };
                    let spec = *reader.spec();
                    let opened = CardPictures::open(self.card, reader)
                        .map_err(unless_lost)
                        .and_then(|pictures| Stream::open(self, &spec, pictures));
                    match opened {
                        Ok(opened) => {
                            tracing::info!(?spec, "encoding");
                            stream = Some(opened);
                            said = None;
                            self.client.send(&Message::Status(State::Live, ""));
                        }
                        Err(Refusal::Fatal(why)) => return Err(why),
                        Err(Refusal::Now(why)) => {
                            self.say(&mut said, State::Refused, why);
                            share.connect_again();
                            continue;
                        }
                    }
                }
                Event::Fresh => {}
                Event::Quiet => continue,
                Event::Down(why) => {
                    stream = None;
                    self.say(&mut said, State::NoWriter, why.to_string());
                    continue;
                }
            }
            if let (Some(stream), Some(reader)) = (&mut stream, share.reader()) {
                encoded += u64::from(stream.encode(reader, self.client)?);
            }
        }
        Ok(encoded)
    }

    fn say(&self, said: &mut Option<String>, state: State, why: String) {
        if said.as_ref() != Some(&why) {
            tracing::warn!(?state, "{why}");
            self.client.send(&Message::Status(state, &why));
            *said = Some(why);
        }
    }
}

/// Why a share cannot be encoded.
enum Refusal {
    /// This share or this moment: another attempt may succeed.
    Now(String),
    /// The card is not usable any more.
    Fatal(Error),
}

fn unless_lost(e: CardError) -> Refusal {
    match e {
        CardError::Vulkan {
            result: vk::Result::ERROR_DEVICE_LOST,
            ..
        } => Refusal::Fatal(Error(format!("the graphics card is lost: {e}"))),
        e => Refusal::Now(e.to_string()),
    }
}

/// One writer's pictures and their encoder.
struct Stream {
    pictures: CardPictures,
    /// `None` only while this is dropped.
    encoder: Option<CardEncoder>,
    /// The writer's number of each picture encoded; the packets come in the same order.
    numbers: Sender<u64>,
    /// Sends the packets. It ends after the encoder has.
    sender: Option<JoinHandle<Result<(), EncodeError>>>,
    /// The pictures handed over whose packets are not sent yet.
    packets: Work,
    last: u64,
    key_wanted: bool,
    last_key: Instant,
    /// The most bits a second, and the last the server asked for.
    highest: u32,
    rate: Option<u32>,
}

impl Stream {
    fn open(watch: &Watch, spec: &ShareSpec, pictures: CardPictures) -> Result<Self, Refusal> {
        let size = |side| u16::try_from(side).map_err(|_| Refusal::Now("too large".into()));
        let (width, height) = (size(spec.width)?, size(spec.height)?);
        let settings = settings(watch.source, watch.rate, spec);
        let (encoder, packets) =
            CardEncoder::new(watch.encoders, settings).map_err(|e| match e {
                EncodeError::DeviceLost => {
                    Refusal::Fatal(Error(format!("the graphics card is lost: {e}")))
                }
                e => Refusal::Now(e.to_string()),
            })?;
        let head = PictureHead {
            key: false,
            codec: watch.source.codec,
            width,
            height,
            number: 0,
            grid_ns: 0,
            encoded_ns: 0,
        };
        let client = watch.client.clone();
        let (numbers, theirs) = channel();
        let work = Work::new("the encoder");
        let owed = work.clone();
        let sender = std::thread::Builder::new()
            .name("packets".into())
            .spawn(move || send(packets, &theirs, head, &client, &owed))
            .map_err(|e| Refusal::Fatal(because("no thread")(e)))?;
        Ok(Self {
            pictures,
            encoder: Some(encoder),
            numbers,
            sender: Some(sender),
            packets: work,
            last: 0,
            key_wanted: false,
            last_key: Instant::now(),
            highest: watch.rate,
            rate: None,
        })
    }

    /// Encodes the newest picture unless it was already; says whether it did.
    fn encode(&mut self, share: &card_share::ShareReader, client: &Client) -> Result<bool, Error> {
        let newest = self.pictures.newest_finished(share, DRAWN_WITHIN);
        let newest = newest.map_err(because(FAILED))?;
        let Some(picture) = newest.filter(|p| p.number > self.last) else {
            return Ok(false);
        };
        if self.last_key.elapsed() >= KEY_PAUSE && client.take_key_wish() {
            self.key_wanted = true;
        }
        let Some(encoder) = &mut self.encoder else {
            return Ok(false);
        };
        let rate = client.rate();
        if rate != self.rate {
            self.rate = rate;
            let bits = rate.unwrap_or(self.highest).min(self.highest);
            let set = encoder.set_rate(bits);
            set.map_err(because(FAILED))?;
            tracing::info!(bits, "another bit rate");
        }
        // Before the packet can come.
        self.packets.begin();
        // SAFETY: the pictures were opened on the encoder's device, each is handed over once and to
        // this encoder alone, and nothing else here acquires one.
        let taken =
            unsafe { encoder.encode_shared(&self.pictures, share, &picture, self.key_wanted) };
        self.last = picture.number;
        if !matches!(taken, Ok(Some(_))) {
            self.packets.not_begun();
        }
        match taken {
            Ok(Some(_)) => {
                // when the thread has ended, the next picture's error says why
                let _ = self.numbers.send(picture.number);
                if self.key_wanted {
                    self.key_wanted = false;
                    self.last_key = Instant::now();
                }
                Ok(true)
            }
            // drawn over meanwhile, or the server is behind: this one is left out of the stream
            Ok(None) | Err(EncodeError::PacketsWait) => Ok(false),
            Err(EncodeError::NobodyTakes) => {
                let ended = self.sender.take().map(JoinHandle::join);
                match ended {
                    Some(Ok(Err(why))) => Err(because(FAILED)(why)),
                    other => Err(Error(format!("the thread that sends has ended: {other:?}"))),
                }
            }
            Err(e) => Err(because(FAILED)(e)),
        }
    }
}

impl Drop for Stream {
    /// Nothing of this stream may be sent once the next one has begun.
    fn drop(&mut self) {
        self.encoder = None;
        if let Some(Err(e)) = self.sender.take().map(JoinHandle::join) {
            tracing::error!("the thread that sends panicked: {e:?}");
        }
    }
}

/// Sends the encoder's packets until it ends.
fn send(
    mut packets: Packets,
    numbers: &Receiver<u64>,
    head: PictureHead,
    client: &Client,
    work: &Work,
) -> Result<(), EncodeError> {
    loop {
        let packet = match packets.next_packet(Duration::from_secs(1)) {
            Ok(Some(packet)) => packet,
            Ok(None) => continue,
            Err(EncodeError::Ended) => return Ok(()),
            Err(e) => return Err(e),
        };
        let encoded_ns = unix_ns();
        let Ok(number) = numbers.recv() else {
            return Ok(());
        };
        let head = PictureHead {
            key: packet.key,
            number,
            grid_ns: packet.grid_ns,
            encoded_ns,
            ..head
        };
        client.send(&Message::Picture(head, &packet.data));
        work.done();
    }
}
