//! A virtual PipeWire sound card whose clock is whoever reads it.
//!
//! Spotify Soloist plays to this node; the decoded audio comes back out as an
//! endless 24-bit WAV on `http://127.0.0.1:<port>/<token>/live.wav`, which the
//! audio engine plays like any other stream. The node drives its own PipeWire
//! graph and only runs a cycle when the reader made room, so the real sound
//! card at the end of the chain sets the pace: no clock drift, no resampling,
//! nothing written to disk.
//!
//! Integer samples on purpose: GStreamer only guarantees bit-exact conversion
//! between integer formats. Soloist sends 32-bit floats, which hold 24-bit
//! audio exactly; samples that are not exact 24-bit values are counted, so the
//! interface can say so instead of assuming.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use libspa as spa;
use pipewire as pw;
use pw::stream::StreamFlags;
use spa::pod::{serialize::PodSerializer, Object, Pod, Value};

use super::gate::Gate;

pub const RATE: u32 = 44_100;
/// Two channels of `f32`, as Soloist sends them.
const FRAME_IN: usize = 8;
/// Two channels of packed 24-bit integers, as the engine reads them.
const FRAME_OUT: usize = 6;
const QUANTUM: usize = 1024;
/// Audio kept between PipeWire and the reader (46 ms). The player holds more of
/// it further on; here it only covers jitter between the two.
const RESERVE: usize = 2 * QUANTUM * FRAME_OUT;
/// What the bridge accepts beyond that before it drops anything.
const CAPACITY: usize = 8 * QUANTUM * FRAME_OUT;
/// Kernel send buffer, for the same reason. Linux doubles the value.
const SEND_BUFFER: libc::c_int = 16 * 1024;
/// A cycle that has not come back after this long never will.
const LOST_CYCLE: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<u8>>,
    filled: Condvar,
    /// Bumped by each new reader; an older reader sees it and leaves.
    reader: AtomicU64,
    reading: AtomicBool,
    /// A triggered cycle has not come back through `process` yet.
    in_cycle: AtomicBool,
    /// Soloist fills its buffers outside the cycle, as PipeWire says of the link
    /// between the two: each cycle hands over what the one before asked for.
    one_late: AtomicBool,
    closing: AtomicBool,
    /// The PipeWire side is gone (server restarted, or an error).
    dead: AtomicBool,
    gate: Arc<Gate>,
    frames: AtomicU64,
    lost: AtomicU64,
    inexact: AtomicU64,
}

/// What went through the bridge since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStats {
    pub frames: u64,
    /// Frames dropped because nobody made room. Must stay at zero.
    pub lost_frames: u64,
    /// Frames that were not exact 24-bit values (lossy source, or a volume
    /// applied before the bridge).
    pub inexact_frames: u64,
}

impl Shared {
    /// A cycle came back. False when what it carries was prepared before a
    /// jump, thus belongs to the old track.
    fn cycle_is_current(&self) -> bool {
        let leftover = self.gate.take_leftover();
        !(leftover && self.one_late.load(SeqCst))
    }

    /// Append interleaved stereo `f32` frames, converted to 24-bit integers.
    fn push(&self, input: &[u8]) {
        // The end of a cycle started before a jump: the old track.
        if self.gate.is_shut() {
            return;
        }
        let frames = input.len() / FRAME_IN;
        let mut out = Vec::with_capacity(frames * FRAME_OUT);
        let mut inexact = 0u64;
        for frame in input.chunks_exact(FRAME_IN) {
            let mut exact = true;
            for s in frame.chunks_exact(4) {
                let (v, e) = to_s24(f32::from_le_bytes([s[0], s[1], s[2], s[3]]));
                exact &= e;
                out.extend_from_slice(&v.to_le_bytes()[..3]);
            }
            inexact += u64::from(!exact);
        }
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        let room = CAPACITY.saturating_sub(q.len()) / FRAME_OUT * FRAME_OUT;
        let taken = out.len().min(room);
        q.extend(&out[..taken]);
        drop(q);
        self.frames.fetch_add(frames as u64, SeqCst);
        self.inexact.fetch_add(inexact, SeqCst);
        if taken < out.len() {
            self.lost
                .fetch_add(((out.len() - taken) / FRAME_OUT) as u64, SeqCst);
        }
        self.filled.notify_all();
    }

    fn take(&self, me: u64, buf: &mut Vec<u8>) -> bool {
        let q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        let (mut q, _) = self
            .filled
            .wait_timeout_while(q, Duration::from_millis(200), |q| {
                q.is_empty() && self.reader.load(SeqCst) == me
            })
            .unwrap_or_else(|p| p.into_inner());
        buf.clear();
        // A replaced reader must not take the start of the new stream.
        if self.reader.load(SeqCst) == me {
            // One cycle at a time: the rest stays here, where a skip can drop it.
            let n = q.len().min(QUANTUM * FRAME_OUT);
            buf.extend(q.drain(..n));
        }
        !buf.is_empty()
    }

    fn new_reader(&self) -> u64 {
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        q.clear();
        let me = self.reader.fetch_add(1, SeqCst) + 1;
        self.reading.store(true, SeqCst);
        self.filled.notify_all();
        me
    }

    /// Stops the card, unless a newer reader has it. Same lock as `new_reader`:
    /// a reader that leaves must not stop the one that arrives meanwhile.
    fn reader_left(&self, me: u64) {
        let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
        if self.reader.load(SeqCst) == me {
            self.reading.store(false, SeqCst);
            q.clear();
        }
    }

    /// `since_last`: time since the last cycle was triggered. A cycle whose
    /// source paused or left halfway never reaches `process`; waiting for it
    /// would silence the card for good.
    fn wants_cycle(&self, since_last: Option<Duration>) -> bool {
        let pending = self.in_cycle.load(SeqCst) && since_last.is_some_and(|t| t < LOST_CYCLE);
        self.reading.load(SeqCst)
            && self.gate.lets_through()
            && !pending
            && self.queue.lock().unwrap_or_else(|p| p.into_inner()).len()
                <= RESERVE - QUANTUM * FRAME_OUT
    }
}

/// Nearest 24-bit integer, and whether the float held exactly that value.
/// Scaling by a power of two is exact, so 24-bit audio survives untouched.
fn to_s24(x: f32) -> (i32, bool) {
    let scaled = x * 8_388_608.0;
    let r = scaled.round_ties_even();
    let v = (r as i32).clamp(-8_388_608, 8_388_607);
    (v, scaled == v as f32)
}

/// WAV header for 24-bit stereo of unknown length (a stream).
fn wav_header() -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF\xff\xff\xff\xffWAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(RATE.to_le_bytes());
    h.extend((RATE * FRAME_OUT as u32).to_le_bytes());
    h.extend((FRAME_OUT as u16).to_le_bytes());
    h.extend(24u16.to_le_bytes());
    h.extend(b"data\xff\xff\xff\xff");
    h
}

const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: audio/x-wav\r\n\
    Cache-Control: no-store\r\nConnection: close\r\n\r\n";

fn serve(mut c: TcpStream, path: &str, s: &Shared) -> std::io::Result<()> {
    c.set_nodelay(true)?;
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    // SAFETY: valid descriptor, and a pointer to a c_int of the given size.
    unsafe {
        libc::setsockopt(
            c.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&SEND_BUFFER as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
    let mut request = String::new();
    let mut reader = BufReader::new(c.try_clone()?.take(8192));
    reader.read_line(&mut request)?;
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        header.clear();
    }
    let mut words = request.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (target, pace) = crate::audio::live_pace::find(target);
    if target != path || !(method == "GET" || method == "HEAD") {
        return c.write_all(
            b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    }
    if method == "HEAD" {
        return c.write_all(OK);
    }
    // The newest reader wins: a rebuilt pipeline connects before the old one
    // has let go. Counted before the answer, which lets the next one connect.
    let me = s.new_reader();
    s.gate.reader_arrived();
    let result = (|| {
        c.write_all(OK)?;
        c.write_all(&wav_header())?;
        let mut block = Vec::new();
        let mut sent = pace.as_ref().map_or(0, |p| p.taken());
        while s.reader.load(SeqCst) == me && !s.closing.load(SeqCst) {
            // Waits while the player has enough: that is the clock.
            let room = pace
                .as_ref()
                .is_none_or(|p| p.wants_more(sent, Duration::from_millis(200)));
            if room && s.take(me, &mut block) {
                sent += block.len() as u64;
                c.write_all(&block)?;
            } else if has_left(&c)? {
                break;
            }
        }
        Ok(())
    })();
    s.reader_left(me);
    result
}

/// True once the reader closed the connection (nothing is written in a pause,
/// so a failed write would not tell).
fn has_left(c: &TcpStream) -> std::io::Result<bool> {
    c.set_nonblocking(true)?;
    let r = c.peek(&mut [0u8; 1]);
    c.set_nonblocking(false)?;
    Ok(match r {
        Ok(n) => n == 0,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    })
}

/// A running bridge. Dropping it removes the sound card and the server.
pub struct Bridge {
    url: String,
    port: u16,
    shared: Arc<Shared>,
    quit: pw::channel::Sender<()>,
    graph: Option<JoinHandle<()>>,
}

impl Bridge {
    /// Creates the node `node_name` and its loopback stream.
    pub fn start(node_name: &str, gate: Arc<Gate>) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            gate,
            ..Default::default()
        });
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("loopback stream: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("loopback stream: {e}"))?
            .port();
        let path = format!(
            "/{}{}",
            uuid::Uuid::new_v4().simple(),
            crate::audio::LIVE_STREAM_SUFFIX
        );
        let url = format!("http://127.0.0.1:{port}{path}");
        {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("soloist-stream".into())
                .spawn(move || {
                    for c in listener.incoming() {
                        if shared.closing.load(SeqCst) {
                            break;
                        }
                        let Ok(c) = c else { continue };
                        let (shared, path) = (Arc::clone(&shared), path.clone());
                        std::thread::spawn(move || {
                            if let Err(e) = serve(c, &path, &shared) {
                                log::debug!("[spotify] stream reader left: {e}");
                            }
                        });
                    }
                })
                .map_err(|e| format!("loopback stream: {e}"))?;
        }

        let (quit, quit_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel();
        let graph = {
            let (shared, name) = (Arc::clone(&shared), node_name.to_string());
            std::thread::Builder::new()
                .name("soloist-bridge".into())
                .spawn(move || {
                    if let Err(e) = run_graph(&name, &shared, quit_rx, &ready_tx) {
                        log::error!("[spotify] PipeWire bridge: {e}");
                        let _ = ready_tx.send(Err(e));
                    }
                    shared.dead.store(true, SeqCst);
                })
                .map_err(|e| format!("PipeWire bridge: {e}"))?
        };
        let bridge = Self {
            url,
            port,
            shared,
            quit,
            graph: Some(graph),
        };
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(bridge),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("PipeWire did not answer".into()),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn is_dead(&self) -> bool {
        self.shared.dead.load(SeqCst)
    }

    pub fn stats(&self) -> BridgeStats {
        BridgeStats {
            frames: self.shared.frames.load(SeqCst),
            lost_frames: self.shared.lost.load(SeqCst),
            inexact_frames: self.shared.inexact.load(SeqCst),
        }
    }

    /// Restart the counters, so they describe the current track.
    pub fn reset_stats(&self) {
        self.shared.frames.store(0, SeqCst);
        self.shared.lost.store(0, SeqCst);
        self.shared.inexact.store(0, SeqCst);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shared.closing.store(true, SeqCst);
        self.shared.filled.notify_all();
        let _ = self.quit.send(());
        // Wake the accept loop so it sees `closing`.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.graph.take() {
            let _ = t.join();
        }
    }
}

fn run_graph(
    name: &str,
    shared: &Arc<Shared>,
    quit: pw::channel::Receiver<()>,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let err = |what: &'static str| move |e: pw::Error| format!("{what}: {e}");
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None).map_err(err("main loop"))?;
    let context = pw::context::ContextRc::new(&main_loop, None).map_err(err("context"))?;
    let core = context
        .connect_rc(None)
        .map_err(err("PipeWire is not reachable"))?;
    let _quit = quit.attach(main_loop.loop_(), {
        let main_loop = main_loop.clone();
        move |()| main_loop.quit()
    });
    // The server going away ends the loop, so the engine can notice.
    let _core_listener = core
        .add_listener_local()
        .error({
            let main_loop = main_loop.clone();
            move |id, _, res, message| {
                log::warn!("[spotify] PipeWire error on {id}: {message} ({res})");
                if id == pw::core::PW_ID_CORE {
                    main_loop.quit();
                }
            }
        })
        .register();

    let props = pw::properties::properties! {
        "media.class" => "Audio/Sink",
        "media.type" => "Audio",
        "node.name" => name,
        "node.description" => "dsone (Spotify)",
        "node.virtual" => "true",
        "node.latency" => format!("{QUANTUM}/{RATE}"),
        "node.rate" => format!("1/{RATE}"),
        "node.force-rate" => RATE.to_string(),
        "node.force-quantum" => QUANTUM.to_string(),
        // Never picked as the desktop's default output.
        "priority.session" => "0",
        "priority.driver" => "100000",
        "resample.disable" => "true",
    };
    let stream =
        pw::stream::StreamRc::new(core.clone(), "dsone-soloist", props).map_err(err("stream"))?;
    let position: Rc<Cell<*mut spa::sys::spa_io_position>> =
        Rc::new(Cell::new(std::ptr::null_mut()));

    let _listener = stream
        .add_local_listener_with_user_data(Arc::clone(shared))
        .io_changed({
            let position = Rc::clone(&position);
            move |_, _, id, area, _| {
                if id == spa::sys::SPA_IO_Position {
                    position.set(area.cast());
                }
            }
        })
        .state_changed({
            let ready = ready.clone();
            move |_, shared, old, new| {
                log::debug!("[spotify] bridge {old:?} -> {new:?}");
                // The graph dropped whatever cycle was under way.
                shared.in_cycle.store(false, SeqCst);
                match new {
                    pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming => {
                        let _ = ready.send(Ok(()));
                    }
                    pw::stream::StreamState::Error(e) => {
                        let _ = ready.send(Err(e));
                    }
                    _ => {}
                }
            }
        })
        .process(|stream, shared| {
            let current = shared.cycle_is_current();
            while let Some(mut buffer) = stream.dequeue_buffer() {
                if let Some(d) = buffer.datas_mut().first_mut() {
                    // An "empty" block means the source was not ready and
                    // PipeWire put silence in its place. The reader sets the
                    // pace, so wait for the real data rather than adding a
                    // 23 ms hole.
                    let empty =
                        d.chunk().as_raw().flags & spa::sys::SPA_CHUNK_FLAG_EMPTY as i32 != 0;
                    if empty || !current {
                        continue;
                    }
                    let (at, len) = (d.chunk().offset() as usize, d.chunk().size() as usize);
                    if let Some(bytes) = d.data().and_then(|b| b.get(at..at + len)) {
                        shared.push(bytes);
                    }
                }
            }
            shared.in_cycle.store(false, SeqCst);
        })
        .register()
        .map_err(err("stream listener"))?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(2);
    let mut channels = [0; spa::param::audio::MAX_CHANNELS];
    channels[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    channels[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(channels);
    let object = Value::Object(Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    });
    let bytes = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &object)
        .map_err(|e| format!("format: {e:?}"))?
        .0
        .into_inner();
    let mut params = [Pod::from_bytes(&bytes).ok_or("format: unreadable")?];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS | StreamFlags::DRIVER,
            &mut params,
        )
        .map_err(err("connect"))?;

    // Whoever plays to this node, and whether it is one cycle late.
    let registry = Rc::new(core.get_registry_rc().map_err(err("registry"))?);
    let links = Rc::new(RefCell::new(HashMap::new()));
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (registry, stream) = (Rc::downgrade(&registry), stream.clone());
            let (links, shared) = (Rc::clone(&links), Arc::clone(shared));
            move |global| {
                let ours = global.type_ == pw::types::ObjectType::Link
                    && global
                        .props
                        .and_then(|p| p.get("link.input.node"))
                        .is_some_and(|id| id.parse() == Ok(stream.node_id()));
                let Some(registry) = registry.upgrade().filter(|_| ours) else {
                    return;
                };
                let link: pw::link::Link = match registry.bind(global) {
                    Ok(link) => link,
                    Err(e) => return log::warn!("[spotify] link not readable: {e}"),
                };
                let shared = Arc::clone(&shared);
                let listener = link
                    .add_listener_local()
                    .info(move |info| {
                        if let Some(late) = info.props().and_then(|p| p.get("link.async")) {
                            shared.one_late.store(late == "true", SeqCst);
                        }
                    })
                    .register();
                links.borrow_mut().insert(global.id, (listener, link));
            }
        })
        .global_remove({
            let links = Rc::clone(&links);
            move |id| {
                links.borrow_mut().remove(&id);
            }
        })
        .register();

    // The clock: one cycle, only when the reader made room.
    let timer = main_loop.loop_().add_timer({
        let (stream, shared) = (stream.clone(), Arc::clone(shared));
        let total = Cell::new(0u64);
        let last = Cell::new(None::<Instant>);
        move |_| {
            // Catch up at twice the normal speed at most, so the source always
            // has time to prepare the next block.
            let half_cycle = Duration::from_micros(QUANTUM as u64 * 500_000 / RATE as u64);
            let since_last = last.get().map(|t| t.elapsed());
            let early = since_last.is_some_and(|t| t < half_cycle);
            if early || !stream.is_driving() || !shared.wants_cycle(since_last) {
                return;
            }
            last.set(Some(Instant::now()));
            let area = position.get();
            if !area.is_null() {
                // SAFETY: the area PipeWire handed to `io_changed`, cleared
                // there when it is taken back; same thread.
                unsafe {
                    let clock = &mut (*area).clock;
                    let mut t: libc::timespec = std::mem::zeroed();
                    libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t);
                    clock.nsec = t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64;
                    clock.rate = spa::sys::spa_fraction {
                        num: 1,
                        denom: RATE,
                    };
                    clock.position = total.get();
                    clock.duration = QUANTUM as u64;
                    clock.delay = 0;
                    clock.rate_diff = 1.0;
                    clock.next_nsec = clock.nsec + QUANTUM as u64 * 1_000_000_000 / RATE as u64;
                }
            }
            shared.in_cycle.store(true, SeqCst);
            total.set(total.get() + QUANTUM as u64);
            if let Err(e) = stream.trigger_process() {
                shared.in_cycle.store(false, SeqCst);
                log::debug!("[spotify] cycle refused: {e}");
            }
        }
    });
    let step = Duration::from_millis(3);
    timer
        .update_timer(Some(step), Some(step))
        .into_result()
        .map_err(|e| format!("timer: {e}"))?;
    main_loop.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_frames(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn every_24_bit_value_survives_the_conversion() {
        for v in (-8_388_608i32..=8_388_607)
            .step_by(97)
            .chain([-8_388_608, -8_388_607, -1, 0, 1, 8_388_606, 8_388_607])
        {
            assert_eq!(to_s24(v as f32 / 8_388_608.0), (v, true));
        }
    }

    #[test]
    fn values_between_two_steps_are_rounded_and_reported() {
        assert_eq!(to_s24(0.25 / 8_388_608.0), (0, false));
        assert_eq!(to_s24(0.75 / 8_388_608.0), (1, false));
    }

    #[test]
    fn out_of_range_and_broken_samples_are_clamped_and_reported() {
        assert_eq!(to_s24(1.0), (8_388_607, false));
        assert_eq!(to_s24(-2.0), (-8_388_608, false));
        assert_eq!(to_s24(f32::NAN), (0, false));
        assert_eq!(to_s24(f32::INFINITY), (8_388_607, false));
    }

    #[test]
    fn push_packs_little_endian_24_bit_and_counts() {
        let s = Shared::default();
        s.push(&f32_frames(&[1.0 / 8_388_608.0, -1.0 / 8_388_608.0]));
        let mut out = Vec::new();
        assert!(s.take(0, &mut out));
        assert_eq!(out, [1, 0, 0, 0xff, 0xff, 0xff]);
        assert_eq!(s.frames.load(SeqCst), 1);
        assert_eq!(s.inexact.load(SeqCst), 0);
        assert!(!s.take(0, &mut out));
    }

    #[test]
    fn an_overflow_is_counted_and_keeps_whole_frames() {
        let s = Shared::default();
        let frames = CAPACITY / FRAME_OUT + 10;
        s.push(&f32_frames(&vec![0.0; frames * 2]));
        assert_eq!(s.lost.load(SeqCst), 10);
        assert_eq!(s.queue.lock().unwrap().len() % FRAME_OUT, 0);
    }

    #[test]
    fn a_cycle_waits_for_a_reader_and_for_room() {
        let s = Shared::default();
        assert!(!s.wants_cycle(None));
        s.reading.store(true, SeqCst);
        assert!(s.wants_cycle(None));
        s.push(&f32_frames(&vec![0.0; 4 * QUANTUM * 2]));
        assert!(!s.wants_cycle(None));
    }

    #[test]
    fn a_reader_that_was_replaced_takes_nothing() {
        let s = Shared::default();
        let old = s.new_reader();
        std::thread::scope(|t| {
            let waiting = t.spawn(|| s.take(old, &mut Vec::new()));
            std::thread::sleep(Duration::from_millis(50));
            let new = s.new_reader();
            s.push(&f32_frames(&[0.5, 0.5]));
            assert!(!waiting.join().unwrap(), "the new stream lost its start");
            assert!(s.take(new, &mut Vec::new()));
        });
    }

    #[test]
    fn a_reader_that_was_replaced_leaves_the_card_running() {
        let s = Shared::default();
        let (old, new) = (s.new_reader(), s.new_reader());
        s.push(&f32_frames(&[0.5, 0.5]));
        s.reader_left(old);
        assert!(s.wants_cycle(None));
        assert!(!s.queue.lock().unwrap().is_empty());
        s.reader_left(new);
        assert!(!s.wants_cycle(None));
    }

    #[test]
    fn nothing_of_the_old_track_passes_during_a_jump() {
        let s = Shared::default();
        s.reading.store(true, SeqCst);
        s.gate.shut(false);
        assert!(!s.wants_cycle(None));
        s.push(&f32_frames(&[0.5, 0.5]));
        assert!(s.queue.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_block_prepared_before_a_jump_is_dropped() {
        for (one_late, expected) in [(true, [false, true]), (false, [true, true])] {
            let s = Shared::default();
            s.one_late.store(one_late, SeqCst);
            assert!(s.cycle_is_current());
            let ticket = s.gate.shut(false);
            s.gate.landed(true);
            s.gate.open_when_done(ticket).await;
            assert_eq!([s.cycle_is_current(), s.cycle_is_current()], expected);
        }
    }

    #[test]
    fn a_cycle_that_never_comes_back_does_not_stop_the_card() {
        let s = Shared::default();
        s.reading.store(true, SeqCst);
        s.in_cycle.store(true, SeqCst);
        assert!(!s.wants_cycle(Some(Duration::from_millis(20))));
        assert!(s.wants_cycle(Some(LOST_CYCLE)));
    }

    fn get(addr: std::net::SocketAddr, path: &str) -> TcpStream {
        let mut c = TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        c
    }

    fn server(shared: &Arc<Shared>) -> std::net::SocketAddr {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = l.local_addr().unwrap();
        let shared = Arc::clone(shared);
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || serve(c, "/secret/live.wav", &shared));
            }
        });
        addr
    }

    #[test]
    fn the_stream_needs_its_token() {
        let shared = Arc::new(Shared::default());
        let mut c = get(server(&shared), "/other/live.wav");
        let mut answer = String::new();
        c.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        assert!(!shared.reading.load(SeqCst));
    }

    #[test]
    fn a_reader_counts_as_soon_as_it_is_answered() {
        // Counted later, two readers answered in turn could swap places, and
        // the older one would keep the stream.
        let shared = Arc::new(Shared::default());
        let addr = server(&shared);
        for n in 1..=2000 {
            let mut c = get(addr, "/secret/live.wav");
            c.read_exact(&mut [0u8; 12]).unwrap();
            assert_eq!(shared.reader.load(SeqCst), n);
            assert!(shared.reading.load(SeqCst));
        }
    }

    #[test]
    fn a_new_reader_takes_over_from_the_previous_one() {
        let shared = Arc::new(Shared::default());
        let addr = server(&shared);
        let mut first = get(addr, "/secret/live.wav");
        let mut head = [0u8; 12];
        first.read_exact(&mut head).unwrap();
        let mut second = get(addr, "/secret/live.wav");
        second.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"HTTP/1.1 200");
        // The first connection is closed by the server, the second stays.
        let mut rest = Vec::new();
        first.read_to_end(&mut rest).unwrap();
        assert!(shared.reading.load(SeqCst));
        shared.push(&f32_frames(&[0.5, -0.5]));
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !seen.ends_with(&[0, 0, 0x40, 0, 0, 0xc0]) {
            let n = second.read(&mut buf).unwrap();
            assert!(n > 0, "stream closed");
            seen.extend_from_slice(&buf[..n]);
        }
    }
}
