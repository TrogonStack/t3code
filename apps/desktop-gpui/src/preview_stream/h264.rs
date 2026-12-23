use super::*;
use bytes::{Buf, Bytes, BytesMut};
use std::ffi::c_void;
use tokio::{
    sync::oneshot,
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const WAIT: Duration = Duration::from_secs(15);

unsafe extern "C" {
    fn device_decoder_create(
        sps: *const u8,
        sps_len: usize,
        pps: *const u8,
        pps_len: usize,
        width: *mut u32,
        height: *mut u32,
    ) -> *mut c_void;
    fn device_decoder_frame(
        decoder: *mut c_void,
        bytes: *const u8,
        length: usize,
        output: *mut u8,
        capacity: usize,
    ) -> bool;
    fn device_decoder_free(decoder: *mut c_void);
}

struct Decoder {
    raw: *mut c_void,
    width: u32,
    height: u32,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // Only the worker owns this non-null session. Decoding is synchronous.
        unsafe { device_decoder_free(self.raw) }
    }
}

impl Decoder {
    fn new(sps: &[u8], pps: &[u8]) -> Option<Self> {
        let (mut width, mut height) = (0, 0);
        // CoreMedia copies the parameter sets before returning and caps both dimensions.
        let raw = unsafe {
            device_decoder_create(
                sps.as_ptr(),
                sps.len(),
                pps.as_ptr(),
                pps.len(),
                &mut width,
                &mut height,
            )
        };
        (!raw.is_null()).then(|| Self { raw, width, height })
    }

    fn frame(&mut self, bytes: &[u8]) -> Option<Arc<RenderImage>> {
        let mut pixels = image::RgbaImage::new(self.width, self.height);
        // VideoToolbox writes tightly packed BGRA directly in GPUI's byte order.
        let ok = unsafe {
            device_decoder_frame(
                self.raw,
                bytes.as_ptr(),
                bytes.len(),
                pixels.as_mut_ptr(),
                pixels.len(),
            )
        };
        ok.then(|| {
            Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
                pixels
            )]))
        })
    }
}

struct Sample {
    parameters: Option<(Bytes, Bytes)>,
    data: Bytes,
    reply: oneshot::Sender<Option<Arc<RenderImage>>>,
}

#[derive(Default)]
struct Video {
    worker: Option<mpsc::Sender<Sample>>,
    sps: Bytes,
    pps: Bytes,
    configured: bool,
    last_frame: Option<Instant>,
}

impl Video {
    fn deadline(&self, started: Instant) -> Result<Instant, End> {
        // Metadata and partial frames can keep the transport busy after video stalls.
        let deadline = self.last_frame.unwrap_or(started) + WAIT;
        (Instant::now() < deadline)
            .then_some(deadline)
            .ok_or(End::Disconnected)
    }

    fn description(&mut self, mut data: Bytes) -> Result<(), End> {
        fn parameter(data: &mut Bytes, kind: u8) -> Result<Bytes, End> {
            let len = data.try_get_u16().map_err(|_| End::Unavailable)? as usize;
            if len == 0 || len > data.len() || data[0] & 31 != kind {
                return Err(End::Unavailable);
            }
            Ok(data.split_to(len))
        }
        // The simulator emits one SPS, one PPS and four-byte NAL lengths.
        if data.len() < 6 || data[0] != 1 || data[4] & 3 != 3 || data[5] & 31 != 1 {
            return Err(End::Unavailable);
        }
        data.advance(6);
        self.sps = parameter(&mut data, 7)?;
        if data.try_get_u8() != Ok(1) {
            return Err(End::Unavailable);
        }
        self.pps = parameter(&mut data, 8)?;
        self.configured = false;
        Ok(())
    }

    async fn submit(&mut self, key: bool, data: Bytes, feed: &Feed) -> Result<(), End> {
        if data.is_empty()
            || !self.configured && (!key || self.sps.is_empty() || self.pps.is_empty())
        {
            return Ok(());
        }
        let worker = self.worker.get_or_insert_with(|| {
            let (tx, mut rx) = mpsc::channel::<Sample>(1);
            tokio::task::spawn_blocking(move || {
                let mut decoder = None;
                while let Some(sample) = rx.blocking_recv() {
                    if let Some((sps, pps)) = sample.parameters {
                        decoder = Decoder::new(&sps, &pps);
                    }
                    let image = decoder
                        .as_mut()
                        .and_then(|decoder| decoder.frame(&sample.data));
                    if sample.reply.send(image).is_err() {
                        break;
                    }
                }
            });
            tx
        });
        let (reply, result) = oneshot::channel();
        let parameters = (!self.configured).then(|| (self.sps.clone(), self.pps.clone()));
        worker
            .send(Sample {
                parameters,
                data,
                reply,
            })
            .await
            .map_err(|_| End::Unavailable)?;
        let image = result.await.ok().flatten().ok_or(End::Unavailable)?;
        self.configured = true;
        self.last_frame = Some(Instant::now());
        feed.publish(View::Frame(image));
        Ok(())
    }

    async fn annex_b(&mut self, mut data: Bytes, feed: &Feed) -> Result<(), End> {
        let mut key = false;
        if data.len() > 16 && data.starts_with(b"SEMU\x01") {
            key = data[5] & 1 != 0;
            data.advance(16);
        }
        let mut sample = Vec::with_capacity(data.len());
        let mut start = None;
        for offset in data
            .windows(3)
            .enumerate()
            .filter_map(|(i, b)| (b == [0, 0, 1]).then_some(i))
            .chain([data.len()])
        {
            if let Some(begin) = start {
                let mut end = offset;
                if offset < data.len() && end > begin && data[end - 1] == 0 {
                    end -= 1;
                }
                if end > begin {
                    let nal = data.slice(begin..end);
                    match nal[0] & 31 {
                        7 => {
                            self.configured &= self.sps == nal;
                            self.sps = nal;
                        }
                        8 => {
                            self.configured &= self.pps == nal;
                            self.pps = nal;
                        }
                        kind @ (1 | 5) => {
                            key |= kind == 5;
                            sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                            sample.extend_from_slice(&nal);
                        }
                        _ => {}
                    }
                }
            }
            start = Some(offset + 3);
        }
        self.submit(key, sample.into(), feed).await
    }
}

pub(super) async fn avcc(hub: Hub<'_>, feed: &Feed) -> Result<(), End> {
    let mut response = timeout(WAIT, async {
        hub.request(
            reqwest::Method::GET,
            &["helper", hub.device, "stream.avcc"],
            &[],
        )
        .await?
        .send()
        .await
        .map_err(|_| End::Disconnected)
    })
    .await
    .map_err(|_| End::Disconnected)??;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Err(End::Unauthorized);
    }
    if response.status() == reqwest::StatusCode::CONFLICT {
        let reason = timeout(WRITE_TIMEOUT, webrtc::bounded_json(response))
            .await
            .map_err(|_| End::Disconnected)??;
        if reason["error"] != "stream_transport_locked" || reason["transport"] != "webrtc" {
            return Err(End::Unavailable);
        }
        return webrtc::play(hub, feed, true).await;
    }
    if !response.status().is_success() {
        return Err(End::Unavailable);
    }
    let mut video = Video::default();
    let mut buffer = BytesMut::new();
    let started = Instant::now();
    feed.publish(View::Waiting);
    loop {
        let chunk = timeout_at(video.deadline(started)?, response.chunk())
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .ok_or(End::Disconnected)?;
        buffer.extend_from_slice(&chunk);
        while buffer.len() >= 4 {
            let len = (&buffer[..]).get_u32() as usize;
            if !(1..=SOCKET_LIMIT).contains(&len) {
                return Err(End::Unavailable);
            }
            if buffer.len() < 4 + len {
                break;
            }
            buffer.advance(4);
            let tag = buffer.get_u8();
            let data = buffer.split_to(len - 1).freeze();
            match tag {
                1 => video.description(data)?,
                2 | 3 => video.submit(tag == 2, data, feed).await?,
                4 if video.last_frame.is_none() => {
                    if let Ok(Some(image)) =
                        tokio::task::spawn_blocking(move || decode(&data)).await
                    {
                        feed.publish(View::Frame(image));
                    }
                }
                7 => return Err(End::Closed),
                _ => {}
            }
        }
    }
}

pub(super) async fn semu(hub: Hub<'_>, feed: &Feed) -> Result<(), End> {
    let mut socket = timeout(WAIT, async {
        let request = hub
            .request(
                reqwest::Method::GET,
                &["ws"],
                &[("device", hub.device), ("frame-meta", "1")],
            )
            .await?
            .build()
            .map_err(|_| End::Unavailable)?;
        let mut url = request.url().clone();
        let scheme = if url.scheme() == "https" { "wss" } else { "ws" };
        url.set_scheme(scheme).map_err(|_| End::Unavailable)?;
        let mut ws = url
            .as_str()
            .into_client_request()
            .map_err(|_| End::Unavailable)?;
        ws.headers_mut().extend(request.headers().clone());
        if !feed.input.permission.load(Ordering::Acquire) {
            return Err(End::Closed);
        }
        open_socket(ws).await
    })
    .await
    .map_err(|_| End::Disconnected)??;
    let mut video = Video::default();
    let started = Instant::now();
    feed.publish(View::Waiting);
    loop {
        let message = timeout_at(video.deadline(started)?, socket.next())
            .await
            .ok()
            .flatten()
            .ok_or(End::Disconnected)?
            .map_err(|_| End::Disconnected)?;
        if !feed.input.permission.load(Ordering::Acquire) {
            return Err(End::Closed);
        }
        match message {
            Message::Binary(data) => video.annex_b(data, feed).await?,
            Message::Text(text) => {
                if serde_json::from_str::<serde_json::Value>(&text)
                    .is_ok_and(|v| v["type"] == "video-session")
                {
                    video = Video {
                        last_frame: video.last_frame,
                        ..Video::default()
                    };
                }
            }
            Message::Close(Some(frame)) if matches!(u16::from(frame.code), 1008 | 4401 | 4403) => {
                return Err(End::Unauthorized);
            }
            Message::Close(_) => return Err(End::Disconnected),
            _ => {}
        }
    }
}
