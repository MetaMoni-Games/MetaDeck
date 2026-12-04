use std::io;
use std::time::Instant;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, split};
use tokio::sync::mpsc::Receiver;

use crate::deck_input::{PointerSpace, input_packet};
use crate::deck_wire::{
    CLIENT_MESSAGE_LIMIT, ClientMessage, Hello, HostMessage, LENGTH_PREFIX_SIZE, Refusal,
    StreamCodec, StreamConfig, VERSION, WireError, check_length, parse_client, write_host,
};

const READ_CHUNK: usize = LENGTH_PREFIX_SIZE + CLIENT_MESSAGE_LIMIT;
const BITS_PER_KILOBIT: u64 = 1000;
const BITS_PER_BYTE: u64 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFrame {
    pub index: u64,
    pub keyframe: bool,
    pub captured: Option<Instant>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encodable {
    pub h264: bool,
    pub hevc: bool,
}

pub trait InputSink {
    fn packet(&mut self, packet: Vec<u8>);
    fn release_all(&mut self);
}

pub struct LiveStream {
    pub frames: Receiver<SourceFrame>,
    pub request_keyframe: Box<dyn FnMut() + Send>,
    pub input: Box<dyn InputSink + Send>,
    pub epoch: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEnd {
    Refused(Refusal),
    Bye,
    Closed,
    SourceEnded,
    OutOfOrder,
    KeyframeTooLarge,
    Wire(WireError),
    Io(io::ErrorKind),
}

pub fn negotiate(hello: &Hello, encodable: Encodable) -> Result<StreamConfig, Refusal> {
    if hello.version != VERSION {
        return Err(Refusal::Version);
    }
    if hello.framerate == 0
        || hello.bitrate_kbps == 0
        || PointerSpace::new(hello.width, hello.height).is_none()
        || !(encodable.h264 || encodable.hevc)
    {
        return Err(Refusal::CannotServe);
    }
    let codec = if hello.hevc && encodable.hevc {
        StreamCodec::Hevc
    } else if hello.h264 && encodable.h264 {
        StreamCodec::H264
    } else {
        return Err(Refusal::NoCodec);
    };
    Ok(StreamConfig {
        codec,
        width: hello.width,
        height: hello.height,
        framerate: hello.framerate,
    })
}

pub async fn refuse<S>(stream: &mut S, refusal: Refusal) -> SessionEnd
where
    S: AsyncWrite + Unpin,
{
    match send(stream, &HostMessage::Refuse(refusal), &mut Vec::new()).await {
        Ok(()) => SessionEnd::Refused(refusal),
        Err(error) => SessionEnd::Io(error.kind()),
    }
}

pub async fn run<S, E, F>(stream: S, encodable: E, start: F) -> SessionEnd
where
    S: AsyncRead + AsyncWrite + Unpin,
    E: FnOnce() -> Encodable,
    F: FnOnce(&StreamConfig, u32) -> Result<LiveStream, Refusal>,
{
    let (mut read, mut write) = split(stream);
    let mut reader = MessageReader::default();
    let hello = match reader.next(&mut read).await {
        Ok(Some(ClientMessage::Hello(hello))) => hello,
        Ok(Some(_)) => return SessionEnd::OutOfOrder,
        Ok(None) => return SessionEnd::Closed,
        Err(error) => return error.into(),
    };
    if hello.version != VERSION {
        return refuse(&mut write, Refusal::Version).await;
    }
    let config = match negotiate(&hello, encodable()) {
        Ok(config) => config,
        Err(refusal) => return refuse(&mut write, refusal).await,
    };
    let space =
        PointerSpace::new(config.width, config.height).expect("negotiate accepted the stream size");
    let mut live = match start(&config, hello.bitrate_kbps) {
        Ok(live) => Held(live),
        Err(refusal) => return refuse(&mut write, refusal).await,
    };
    let LiveStream {
        frames,
        request_keyframe,
        input,
        epoch,
    } = &mut live.0;
    let mut ears = Ears {
        read: &mut read,
        reader: &mut reader,
        space,
        request_keyframe: request_keyframe.as_mut(),
        input: input.as_mut(),
    };
    let source = Source {
        frames,
        epoch: *epoch,
        frame_limit: u64::from(hello.bitrate_kbps) * BITS_PER_KILOBIT / BITS_PER_BYTE,
    };
    serve(&mut write, &mut ears, source, &config).await
}

struct Source<'a> {
    frames: &'a mut Receiver<SourceFrame>,
    epoch: Instant,
    frame_limit: u64,
}

struct Held(LiveStream);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.input.release_all();
    }
}

struct Ears<'a, R> {
    read: &'a mut R,
    reader: &'a mut MessageReader,
    space: PointerSpace,
    request_keyframe: &'a mut (dyn FnMut() + Send),
    input: &'a mut (dyn InputSink + Send),
}

impl<R: AsyncRead + Unpin> Ears<'_, R> {
    async fn hear(&mut self) -> Option<SessionEnd> {
        match self.reader.next(self.read).await {
            Ok(Some(ClientMessage::Hello(_))) => Some(SessionEnd::OutOfOrder),
            Ok(Some(ClientMessage::Bye)) => Some(SessionEnd::Bye),
            Ok(Some(ClientMessage::KeyframeRequest)) => {
                (self.request_keyframe)();
                None
            }
            Ok(Some(input)) => {
                if let Some(packet) = input_packet(&input, self.space) {
                    self.input.packet(packet);
                }
                None
            }
            Ok(None) => Some(SessionEnd::Closed),
            Err(error) => Some(error.into()),
        }
    }
}

async fn serve<R, W>(
    write: &mut W,
    ears: &mut Ears<'_, R>,
    source: Source<'_>,
    config: &StreamConfig,
) -> SessionEnd
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut out = Vec::new();
    write_host(&HostMessage::Config(*config), &mut out);
    if let Some(end) = send_listening(write, ears, &out).await {
        return end;
    }

    let mut gate = SendGate::default();
    loop {
        tokio::select! {
            frame = source.frames.recv() => {
                let Some(frame) = frame else {
                    return match send(write, &HostMessage::Bye, &mut out).await {
                        Ok(()) => SessionEnd::SourceEnded,
                        Err(error) => SessionEnd::Io(error.kind()),
                    };
                };
                let fits = frame.data.len() as u64 <= source.frame_limit;
                if frame.keyframe && !fits {
                    return match send(write, &HostMessage::Bye, &mut out).await {
                        Ok(()) => SessionEnd::KeyframeTooLarge,
                        Err(error) => SessionEnd::Io(error.kind()),
                    };
                }
                match gate.admit(frame.index, frame.keyframe, fits) {
                    Admit::Send => {
                        let message = HostMessage::Frame {
                            frame_index: frame.index,
                            keyframe: frame.keyframe,
                            capture_micros: capture_micros(frame.captured, source.epoch),
                            access_unit: &frame.data,
                        };
                        out.clear();
                        write_host(&message, &mut out);
                        if let Some(end) = send_listening(write, ears, &out).await {
                            return end;
                        }
                    }
                    Admit::Hold => {}
                    Admit::HoldAndAsk => (ears.request_keyframe)(),
                }
            }
            end = ears.hear() => {
                if let Some(end) = end {
                    return end;
                }
            }
        }
    }
}

async fn send_listening<R, W>(
    write: &mut W,
    ears: &mut Ears<'_, R>,
    bytes: &[u8],
) -> Option<SessionEnd>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let writing = async {
        write.write_all(bytes).await?;
        write.flush().await
    };
    tokio::pin!(writing);
    loop {
        tokio::select! {
            written = &mut writing => {
                return written.err().map(|error| SessionEnd::Io(error.kind()));
            }
            end = ears.hear() => {
                if end.is_some() {
                    return end;
                }
            }
        }
    }
}

fn capture_micros(captured: Option<Instant>, epoch: Instant) -> u64 {
    captured.map_or(0, |captured| {
        u64::try_from(captured.saturating_duration_since(epoch).as_micros()).unwrap_or(u64::MAX)
    })
}

async fn send<S>(stream: &mut S, message: &HostMessage<'_>, out: &mut Vec<u8>) -> io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    out.clear();
    write_host(message, out);
    stream.write_all(out).await?;
    stream.flush().await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admit {
    Send,
    Hold,
    HoldAndAsk,
}

#[derive(Debug)]
struct SendGate {
    last_sent: Option<u64>,
    needs_keyframe: bool,
    asked: bool,
}

impl Default for SendGate {
    fn default() -> Self {
        Self {
            last_sent: None,
            needs_keyframe: true,
            asked: false,
        }
    }
}

impl SendGate {
    fn admit(&mut self, index: u64, keyframe: bool, fits: bool) -> Admit {
        let continues = self.last_sent.and_then(|last| last.checked_add(1)) == Some(index);
        if fits && (keyframe || (!self.needs_keyframe && continues)) {
            self.last_sent = Some(index);
            self.needs_keyframe = false;
            self.asked = false;
            return Admit::Send;
        }
        self.needs_keyframe = true;
        if self.asked {
            Admit::Hold
        } else {
            self.asked = true;
            Admit::HoldAndAsk
        }
    }
}

enum ReadError {
    Wire(WireError),
    Io(io::Error),
}

impl From<ReadError> for SessionEnd {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Wire(error) => SessionEnd::Wire(error),
            ReadError::Io(error) => SessionEnd::Io(error.kind()),
        }
    }
}

#[derive(Default)]
struct MessageReader {
    pending: Vec<u8>,
}

impl MessageReader {
    async fn next<R>(&mut self, stream: &mut R) -> Result<Option<ClientMessage>, ReadError>
    where
        R: AsyncRead + Unpin,
    {
        loop {
            if let Some(prefix) = self.pending.first_chunk::<LENGTH_PREFIX_SIZE>() {
                let length = check_length(u32::from_be_bytes(*prefix)).map_err(ReadError::Wire)?;
                let end = LENGTH_PREFIX_SIZE + length;
                if self.pending.len() >= end {
                    let message = parse_client(&self.pending[LENGTH_PREFIX_SIZE..end])
                        .map_err(ReadError::Wire)?;
                    self.pending.drain(..end);
                    return Ok(Some(message));
                }
            }
            let mut chunk = [0; READ_CHUNK];
            let read = stream.read(&mut chunk).await.map_err(ReadError::Io)?;
            if read == 0 {
                return Ok(None);
            }
            self.pending.extend_from_slice(&chunk[..read]);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use meta_deck_proto::input::packet::InputPacket;
    use tokio::io::DuplexStream;
    use tokio::sync::mpsc::{Sender, channel};
    use tokio::task::JoinHandle;

    use super::*;

    const PIPE: usize = 1 << 16;
    const HELLO: &str = "00 00 00 14 01 00 01 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 4e 20 03";
    const CONFIG_HEVC: &str = "00 00 00 0e 02 02 00 00 07 80 00 00 04 38 00 00 00 3c";
    const BOTH: Encodable = Encodable {
        h264: true,
        hevc: true,
    };

    fn hex(text: &str) -> Vec<u8> {
        text.split(' ')
            .map(|byte| u8::from_str_radix(byte, 16).expect("hex byte"))
            .collect()
    }

    #[derive(Default)]
    struct Seen {
        packets: Mutex<Vec<Vec<u8>>>,
        releases: AtomicUsize,
        keyframes: AtomicUsize,
        starts: AtomicUsize,
    }

    struct Sink(Arc<Seen>);

    impl InputSink for Sink {
        fn packet(&mut self, packet: Vec<u8>) {
            self.0.packets.lock().expect("test mutex").push(packet);
        }

        fn release_all(&mut self) {
            self.0.releases.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Rig {
        client: DuplexStream,
        frames: Sender<SourceFrame>,
        seen: Arc<Seen>,
        session: JoinHandle<SessionEnd>,
        epoch: Instant,
    }

    fn rig_with(encodable: Encodable, verdict: Result<(), Refusal>) -> Rig {
        let (client, host) = tokio::io::duplex(PIPE);
        let (frames, receiver) = channel(8);
        let seen = Arc::new(Seen::default());
        let epoch = Instant::now();
        let for_start = Arc::clone(&seen);
        let session = tokio::spawn(run(
            host,
            move || encodable,
            move |_config, _bitrate| {
                for_start.starts.fetch_add(1, Ordering::SeqCst);
                verdict?;
                let for_keyframes = Arc::clone(&for_start);
                Ok(LiveStream {
                    frames: receiver,
                    request_keyframe: Box::new(move || {
                        for_keyframes.keyframes.fetch_add(1, Ordering::SeqCst);
                    }),
                    input: Box::new(Sink(Arc::clone(&for_start))),
                    epoch,
                })
            },
        ));
        Rig {
            client,
            frames,
            seen,
            session,
            epoch,
        }
    }

    fn rig() -> Rig {
        rig_with(BOTH, Ok(()))
    }

    impl Rig {
        async fn say(&mut self, text: &str) {
            self.client
                .write_all(&hex(text))
                .await
                .expect("client write");
        }

        async fn hear(&mut self, text: &str) {
            let expected = hex(text);
            let mut got = vec![0; expected.len()];
            self.client.read_exact(&mut got).await.expect("client read");
            assert_eq!(got, expected);
        }

        async fn greet(&mut self) {
            self.say(HELLO).await;
            self.hear(CONFIG_HEVC).await;
        }

        async fn frame(&self, index: u64, keyframe: bool, data: &[u8]) {
            self.frames
                .send(SourceFrame {
                    index,
                    keyframe,
                    captured: None,
                    data: data.to_vec(),
                })
                .await
                .expect("session is receiving");
        }

        async fn end(self) -> (SessionEnd, Arc<Seen>, Vec<u8>) {
            let Rig {
                mut client,
                frames,
                seen,
                session,
                ..
            } = self;
            let end = session.await.expect("session task");
            drop(frames);
            let mut rest = Vec::new();
            client.read_to_end(&mut rest).await.expect("client drain");
            (end, seen, rest)
        }

        async fn settle(&self, done: impl Fn(&Seen) -> bool) {
            tokio::time::timeout(Duration::from_secs(5), async {
                while !done(&self.seen) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("the session reacted");
        }
    }

    #[test]
    fn negotiation_checks_version_then_request_then_codec() {
        let hello = Hello {
            version: VERSION,
            width: 1920,
            height: 1080,
            framerate: 60,
            bitrate_kbps: 20000,
            h264: true,
            hevc: true,
        };
        let only_h264 = Encodable {
            h264: true,
            hevc: false,
        };
        let nothing = Encodable {
            h264: false,
            hevc: false,
        };
        assert_eq!(
            negotiate(&hello, BOTH).map(|config| config.codec),
            Ok(StreamCodec::Hevc)
        );
        assert_eq!(
            negotiate(&hello, only_h264).map(|config| config.codec),
            Ok(StreamCodec::H264)
        );
        assert_eq!(negotiate(&hello, nothing), Err(Refusal::CannotServe));
        let hevc_only_client = Hello {
            h264: false,
            ..hello
        };
        assert_eq!(
            negotiate(&hevc_only_client, only_h264),
            Err(Refusal::NoCodec)
        );
        for bad in [
            Hello { width: 0, ..hello },
            Hello { height: 0, ..hello },
            Hello {
                framerate: 0,
                ..hello
            },
            Hello {
                bitrate_kbps: 0,
                ..hello
            },
            Hello {
                width: 32768,
                ..hello
            },
        ] {
            assert_eq!(negotiate(&bad, BOTH), Err(Refusal::CannotServe));
        }
        let other_version = Hello {
            version: 2,
            width: 0,
            h264: false,
            hevc: false,
            ..hello
        };
        assert_eq!(negotiate(&other_version, BOTH), Err(Refusal::Version));
    }

    #[test]
    fn the_gate_sends_only_what_a_decoder_can_follow() {
        let mut gate = SendGate::default();
        assert_eq!(gate.admit(1, false, true), Admit::HoldAndAsk);
        assert_eq!(gate.admit(2, false, true), Admit::Hold);
        assert_eq!(gate.admit(3, true, true), Admit::Send);
        assert_eq!(gate.admit(4, false, true), Admit::Send);
        assert_eq!(gate.admit(6, false, true), Admit::HoldAndAsk);
        assert_eq!(gate.admit(7, false, true), Admit::Hold);
        assert_eq!(gate.admit(8, true, true), Admit::Send);
        assert_eq!(gate.admit(9, false, false), Admit::HoldAndAsk);
        assert_eq!(gate.admit(10, false, true), Admit::Hold);
        assert_eq!(gate.admit(11, false, true), Admit::Hold);
        assert_eq!(gate.admit(12, true, true), Admit::Send);
    }

    #[tokio::test]
    async fn hello_gets_the_config_and_the_first_keyframe() {
        let mut rig = rig();
        rig.greet().await;
        rig.frame(7, true, &[0xde, 0xad, 0xbe, 0xef]).await;
        rig.hear("00 00 00 16 04 00 00 00 00 00 00 00 07 01 00 00 00 00 00 00 00 00 de ad be ef")
            .await;
        rig.say("00 00 00 01 0b").await;
        let (end, seen, rest) = rig.end().await;
        assert_eq!(end, SessionEnd::Bye);
        assert_eq!(seen.starts.load(Ordering::SeqCst), 1);
        assert_eq!(seen.releases.load(Ordering::SeqCst), 1);
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn a_capture_time_is_sent_as_microseconds_since_the_epoch() {
        let mut rig = rig();
        rig.greet().await;
        rig.frames
            .send(SourceFrame {
                index: 1,
                keyframe: true,
                captured: Some(rig.epoch + Duration::from_secs(1)),
                data: Vec::new(),
            })
            .await
            .expect("session is receiving");
        rig.hear("00 00 00 12 04 00 00 00 00 00 00 00 01 01 00 00 00 00 00 0f 42 40")
            .await;
    }

    #[tokio::test]
    async fn a_refused_hello_starts_nothing() {
        let mut rig = rig();
        rig.say("00 00 00 14 01 00 02 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 4e 20 03")
            .await;
        rig.hear("00 00 00 02 03 01").await;
        let (end, seen, rest) = rig.end().await;
        assert_eq!(end, SessionEnd::Refused(Refusal::Version));
        assert_eq!(seen.starts.load(Ordering::SeqCst), 0);
        assert_eq!(seen.releases.load(Ordering::SeqCst), 0);
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn a_start_that_fails_is_told_to_the_client() {
        let mut rig = rig_with(BOTH, Err(Refusal::CannotServe));
        rig.say(HELLO).await;
        rig.hear("00 00 00 02 03 04").await;
        let (end, seen, _) = rig.end().await;
        assert_eq!(end, SessionEnd::Refused(Refusal::CannotServe));
        assert_eq!(seen.starts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn anything_before_hello_ends_the_session_silently() {
        let mut rig = rig();
        rig.say("00 00 00 05 06 03 c0 02 1c").await;
        let (end, seen, rest) = rig.end().await;
        assert_eq!(end, SessionEnd::OutOfOrder);
        assert_eq!(seen.starts.load(Ordering::SeqCst), 0);
        assert!(rest.is_empty());
    }

    #[tokio::test]
    async fn a_second_hello_ends_the_session_and_releases_input() {
        let mut rig = rig();
        rig.greet().await;
        rig.say(HELLO).await;
        let (end, seen, _) = rig.end().await;
        assert_eq!(end, SessionEnd::OutOfOrder);
        assert_eq!(seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn frames_after_a_gap_wait_for_a_keyframe_and_ask_once() {
        let mut rig = rig();
        rig.greet().await;
        rig.frame(1, true, &[1]).await;
        rig.frame(2, false, &[2]).await;
        rig.frame(4, false, &[4]).await;
        rig.frame(5, false, &[5]).await;
        rig.frame(6, true, &[6]).await;
        rig.hear("00 00 00 13 04 00 00 00 00 00 00 00 01 01 00 00 00 00 00 00 00 00 01")
            .await;
        rig.hear("00 00 00 13 04 00 00 00 00 00 00 00 02 00 00 00 00 00 00 00 00 00 02")
            .await;
        rig.hear("00 00 00 13 04 00 00 00 00 00 00 00 06 01 00 00 00 00 00 00 00 00 06")
            .await;
        assert_eq!(rig.seen.keyframes.load(Ordering::SeqCst), 1);
    }

    const HELLO_ONE_KILOBIT: &str =
        "00 00 00 14 01 00 01 00 00 07 80 00 00 04 38 00 00 00 3c 00 00 00 01 03";

    #[tokio::test]
    async fn a_frame_above_one_second_of_bitrate_is_not_sent() {
        let mut rig = rig();
        rig.say(HELLO_ONE_KILOBIT).await;
        rig.hear(CONFIG_HEVC).await;
        rig.frame(1, true, &[1; 125]).await;
        rig.frame(2, false, &[0; 126]).await;
        rig.frame(3, false, &[3]).await;
        rig.frame(4, true, &[9; 125]).await;
        let mut first = [0; 22 + 125];
        rig.client.read_exact(&mut first).await.expect("frame one");
        let mut header = [0; 22];
        rig.client
            .read_exact(&mut header)
            .await
            .expect("frame header");
        assert_eq!(
            header.to_vec(),
            hex("00 00 00 8f 04 00 00 00 00 00 00 00 04 01 00 00 00 00 00 00 00 00")
        );
        assert_eq!(rig.seen.keyframes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_keyframe_that_cannot_fit_ends_the_session_with_bye() {
        let mut rig = rig();
        rig.say(HELLO_ONE_KILOBIT).await;
        rig.hear(CONFIG_HEVC).await;
        rig.frame(1, true, &[0; 126]).await;
        let (end, seen, rest) = rig.end().await;
        assert_eq!(end, SessionEnd::KeyframeTooLarge);
        assert_eq!(rest, hex("00 00 00 01 0b"));
        assert_eq!(seen.keyframes.load(Ordering::SeqCst), 0);
        assert_eq!(seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn input_and_bye_are_heard_while_a_frame_write_is_stuck() {
        let mut rig = rig();
        rig.greet().await;
        rig.frame(1, true, &vec![7; PIPE * 2]).await;
        rig.say("00 00 00 03 07 01 01").await;
        rig.settle(|seen| seen.packets.lock().expect("test mutex").len() == 1)
            .await;
        rig.say("00 00 00 01 0b").await;
        let end = rig.session.await.expect("session task");
        assert_eq!(end, SessionEnd::Bye);
        assert_eq!(rig.seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_session_dropped_midway_still_releases_input() {
        let mut rig = rig();
        rig.greet().await;
        rig.session.abort();
        let _ = (&mut rig.session).await;
        assert_eq!(rig.seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn input_messages_reach_the_sink_as_packets() {
        let mut rig = rig();
        rig.greet().await;
        rig.say("00 00 00 05 06 03 c0 02 1c 00 00 00 03 07 01 01")
            .await;
        rig.say("00 00 00 05 09 01 00 01 00").await;
        rig.say("00 00 00 04 0a ed 95 9c").await;
        rig.settle(|seen| seen.packets.lock().expect("test mutex").len() == 3)
            .await;
        {
            let packets = rig.seen.packets.lock().expect("test mutex");
            assert_eq!(
                InputPacket::parse(&packets[0]),
                Ok(InputPacket::AbsoluteMouse {
                    x: 960,
                    y: 540,
                    width: 1920,
                    height: 1080
                })
            );
            assert_eq!(
                InputPacket::parse(&packets[1]),
                Ok(InputPacket::MouseButton {
                    release: false,
                    button: 1
                })
            );
            assert_eq!(
                InputPacket::parse(&packets[2]),
                Ok(InputPacket::Unicode {
                    text: "\u{d55c}".as_bytes()
                })
            );
        }
        drop(rig.client);
        let end = rig.session.await.expect("session task");
        assert_eq!(end, SessionEnd::Closed);
        assert_eq!(rig.seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_keyframe_request_is_passed_on() {
        let mut rig = rig();
        rig.greet().await;
        rig.say("00 00 00 01 05").await;
        rig.settle(|seen| seen.keyframes.load(Ordering::SeqCst) == 1)
            .await;
    }

    #[tokio::test]
    async fn a_malformed_message_ends_the_session_and_releases_input() {
        let mut rig = rig();
        rig.greet().await;
        rig.say("00 00 00 15").await;
        let (end, seen, _) = rig.end().await;
        assert_eq!(end, SessionEnd::Wire(WireError::OverLimit(21)));
        assert_eq!(seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_source_ending_says_bye() {
        let mut rig = rig();
        rig.greet().await;
        let Rig {
            mut client,
            frames,
            seen,
            session,
            ..
        } = rig;
        drop(frames);
        let mut bye = [0; 5];
        client.read_exact(&mut bye).await.expect("bye");
        assert_eq!(bye.to_vec(), hex("00 00 00 01 0b"));
        assert_eq!(
            session.await.expect("session task"),
            SessionEnd::SourceEnded
        );
        assert_eq!(seen.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_listener_can_refuse_without_a_session() {
        let (mut client, mut host) = tokio::io::duplex(PIPE);
        assert_eq!(
            refuse(&mut host, Refusal::Busy).await,
            SessionEnd::Refused(Refusal::Busy)
        );
        drop(host);
        let mut got = Vec::new();
        client.read_to_end(&mut got).await.expect("client read");
        assert_eq!(got, hex("00 00 00 02 03 02"));
    }
}
