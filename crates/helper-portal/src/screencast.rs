//! Capture one monitor at a time from a resident ScreenCast stream (`capture-portal --screencast`, issue #67).
//!
//! The Screenshot portal draws the whole desktop and the helper crops it: about 0.8 s at integer scales and about 4 s at a
//! fractional scale. A ScreenCast stream is one monitor at its own physical size, so no cropping and no scale mixing, and
//! a PipeWire client in this process keeps the **latest frame** of every monitor: a capture is a PNG of what is there.
//!
//! The stream is damage-driven: a monitor whose picture does not change sends nothing, and a new consumer is not sent the
//! current picture (measured, issue #16). So a monitor that has not sent a frame yet has none, and the caller falls back to
//! the Screenshot portal for it. A frame that is already there is the current picture by definition: if nothing changed, the
//! last frame is still right.
//!
//! The session is the helper's own (not `input-portal`'s): a ScreenCast session with its own restore token, so the first
//! start shows the "share screen" dialog once, and later starts restore without one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::frame::{Frame, Layout};

/// A frame and when it arrived.
struct Held {
    frame: Frame,
    at: Instant,
}

/// The latest frame of every stream, by the stream's PipeWire node id. Shared between the PipeWire thread (which writes)
/// and the capture (which reads).
#[derive(Clone, Default)]
pub struct Store {
    frames: Arc<Mutex<HashMap<u32, Held>>>,
}

impl Store {
    pub fn put(&self, node: u32, frame: Frame) {
        self.frames.lock().unwrap().insert(
            node,
            Held {
                frame,
                at: Instant::now(),
            },
        );
    }

    /// The latest frame of the node, and how long ago it arrived, if there is one **of the size wanted** (a frame of
    /// another size is from before the monitor changed its mode, and is not the monitor's picture any more).
    pub fn latest(
        &self,
        node: u32,
        width: u32,
        height: u32,
    ) -> Option<(Frame, std::time::Duration)> {
        let frames = self.frames.lock().unwrap();
        let held = frames.get(&node)?;
        (held.frame.width == width && held.frame.height == height)
            .then(|| (held.frame.clone(), held.at.elapsed()))
    }

    /// The nodes that have a frame (for a log line).
    pub fn nodes(&self) -> Vec<u32> {
        let mut nodes: Vec<u32> = self.frames.lock().unwrap().keys().copied().collect();
        nodes.sort_unstable();
        nodes
    }
}

/// What a PipeWire `spa_video_format` is, for the layouts the helper asks for; `None` for anything else.
pub fn layout_of(raw: u32) -> Option<Layout> {
    // the values of SPA_VIDEO_FORMAT_*: RGBx 7, BGRx 8, RGBA 11, BGRA 12 (spa/param/video/raw.h)
    match raw {
        7 => Some(Layout::Rgbx),
        8 => Some(Layout::Bgrx),
        11 => Some(Layout::Rgba),
        12 => Some(Layout::Bgra),
        _ => None,
    }
}

/// A running ScreenCast session: the frames, which node is which monitor, and the session itself (closing it would end
/// the streams, so it is kept as long as this value lives).
pub struct Cast {
    pub store: Store,
    /// monitor name → PipeWire node id
    pub nodes: HashMap<String, Node>,
    _session: ashpd::desktop::Session<ashpd::desktop::screencast::Screencast>,
}

/// Starts the helper's own ScreenCast session (a "share screen" dialog the first time, none once its restore token is
/// stored), matches its streams to `monitors`, and starts keeping their frames.
pub async fn start(monitors: &[computer_use_core::Monitor]) -> Result<Cast, String> {
    use ashpd::desktop::{
        screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
        PersistMode,
    };

    use crate::mapping::{match_streams, Stream};
    use crate::state;

    let token_file = state::token_path_named(|k| std::env::var(k).ok(), "screencast-restore-token");
    let token = token_file.as_deref().and_then(state::read_token);
    let portal = Screencast::new()
        .await
        .map_err(|e| format!("the ScreenCast portal is not available: {e}"))?;
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(|e| format!("cannot create a ScreenCast session: {e}"))?;
    portal
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::HIDDEN)
                .set_sources(SourceType::MONITOR)
                .set_multiple(true)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token.as_deref()),
        )
        .await
        .map_err(|e| format!("cannot select the monitors to share: {e}"))?;
    let started = portal
        .start(&session, None, Default::default())
        .await
        .map_err(|e| format!("cannot start the ScreenCast session: {e}"))?
        .response()
        .map_err(|e| format!("the ScreenCast session was not approved: {e}"))?;
    if let (Some(new), Some(path)) = (started.restore_token(), &token_file) {
        // the token is single-use: keep the new one
        let _ = state::write_token(path, new);
    }
    let streams: Vec<Stream> = started
        .streams()
        .iter()
        .filter_map(|s| {
            let (x, y) = s.position()?;
            let (w, h) = s.size()?;
            Some(Stream {
                node_id: s.pipe_wire_node_id(),
                x,
                y,
                width: u32::try_from(w).ok()?,
                height: u32::try_from(h).ok()?,
            })
        })
        .collect();
    let pairs = match_streams(monitors, &streams)
        .map_err(|e| format!("the streams do not match the monitors: {e}"))?;
    let nodes: HashMap<String, Node> = pairs
        .iter()
        .map(|(i, stream)| (monitors[*i].name.clone(), stream.node_id))
        .collect();
    let fd = portal
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .map_err(|e| format!("cannot open the PipeWire remote: {e}"))?;
    let store = Store::default();
    spawn(fd, nodes.values().copied().collect(), store.clone())?;
    Ok(Cast {
        store,
        nodes,
        _session: session,
    })
}

/// A stream to keep: the PipeWire node the portal gave for one monitor.
pub type Node = u32;

/// Connects to the portal's PipeWire remote and keeps the latest frame of every node in `store`, on a thread of its
/// own (PipeWire objects cannot leave the thread that made them). Returns once the thread has connected all the
/// streams, or with why it could not; the thread then runs for the life of the process.
pub fn spawn(fd: std::os::fd::OwnedFd, nodes: Vec<Node>, store: Store) -> Result<(), String> {
    let (ready, wait) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::Builder::new()
        .name("screencast".into())
        .spawn(move || {
            if let Err(e) = run(fd, &nodes, &store, &ready) {
                // before `ready` this is the answer to `spawn`; after it, there is nobody to tell
                let _ = ready.send(Err(e.clone()));
                eprintln!("capture-portal: the ScreenCast stream stopped: {e}");
            }
        })
        .map_err(|e| format!("cannot start the PipeWire thread: {e}"))?;
    wait.recv()
        .map_err(|_| "the PipeWire thread ended before it was ready".to_string())?
}

struct Format {
    width: u32,
    height: u32,
    layout: Option<Layout>,
}

fn run(
    fd: std::os::fd::OwnedFd,
    nodes: &[Node],
    store: &Store,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    use pipewire as pw;
    use pw::spa;
    use spa::param::video::{VideoFormat, VideoInfoRaw};
    use spa::pod::{Object, Pod, Property, Value};
    use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle};

    let err = |what: &str, e: &dyn std::fmt::Display| format!("{what}: {e}");
    pw::init();
    let main_loop =
        pw::main_loop::MainLoopRc::new(None).map_err(|e| err("PipeWire main loop", &e))?;
    let context =
        pw::context::ContextRc::new(&main_loop, None).map_err(|e| err("PipeWire context", &e))?;
    let core = context
        .connect_fd_rc(fd, None)
        .map_err(|e| err("connecting to the portal's PipeWire remote", &e))?;

    // What is asked for: the four 32-bit layouts a desktop is shared in, any size, up to 60 frames a second, and no
    // modifiers, so that the buffers are memory (not DMA-BUF) and can be read here.
    let formats = Value::Choice(spa::pod::ChoiceValue::Id(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Enum {
            default: Id(VideoFormat::BGRx.as_raw()),
            alternatives: vec![
                Id(VideoFormat::BGRx.as_raw()),
                Id(VideoFormat::BGRA.as_raw()),
                Id(VideoFormat::RGBx.as_raw()),
                Id(VideoFormat::RGBA.as_raw()),
            ],
        },
    )));
    let sizes = Value::Choice(spa::pod::ChoiceValue::Rectangle(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Rectangle {
                width: 1920,
                height: 1080,
            },
            min: Rectangle {
                width: 1,
                height: 1,
            },
            max: Rectangle {
                width: 16384,
                height: 16384,
            },
        },
    )));
    let rates = Value::Choice(spa::pod::ChoiceValue::Fraction(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Fraction { num: 30, denom: 1 },
            min: Fraction { num: 0, denom: 1 },
            max: Fraction { num: 60, denom: 1 },
        },
    )));
    let object = Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: spa::param::ParamType::EnumFormat.as_raw(),
        properties: vec![
            Property::new(
                spa::sys::SPA_FORMAT_mediaType,
                Value::Id(Id(spa::sys::SPA_MEDIA_TYPE_video)),
            ),
            Property::new(
                spa::sys::SPA_FORMAT_mediaSubtype,
                Value::Id(Id(spa::sys::SPA_MEDIA_SUBTYPE_raw)),
            ),
            Property::new(spa::sys::SPA_FORMAT_VIDEO_format, formats),
            Property::new(spa::sys::SPA_FORMAT_VIDEO_size, sizes),
            Property::new(spa::sys::SPA_FORMAT_VIDEO_framerate, rates),
        ],
    };
    let bytes: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(object),
    )
    .map_err(|e| err("building the format request", &e))?
    .0
    .into_inner();

    let mut streams = Vec::new();
    for &node in nodes {
        let stream = pw::stream::StreamBox::new(
            &core,
            "hid-computer-use-mcp",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|e| err("creating a stream", &e))?;
        let store = store.clone();
        let listener = stream
            .add_local_listener_with_user_data(Format {
                width: 0,
                height: 0,
                layout: None,
            })
            .param_changed(move |_, format, id, param| {
                let Some(param) = param else { return };
                if id != spa::param::ParamType::Format.as_raw() {
                    return;
                }
                let mut info = VideoInfoRaw::new();
                if info.parse(param).is_err() {
                    return;
                }
                let size = info.size();
                format.width = size.width;
                format.height = size.height;
                format.layout = layout_of(info.format().as_raw());
            })
            .process(move |stream, format| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let Some(layout) = format.layout else { return };
                let Some(data) = buffer.datas_mut().first_mut() else {
                    return;
                };
                let (stride, offset, size) = {
                    let chunk = data.chunk();
                    (
                        chunk.stride(),
                        chunk.offset() as usize,
                        chunk.size() as usize,
                    )
                };
                let Some(bytes) = data.data() else { return };
                // an empty chunk is a buffer with no new picture (e.g. only the cursor moved in a metadata-only mode)
                let end = bytes.len().min(offset + size);
                if stride <= 0 || size == 0 || offset >= end {
                    return;
                }
                store.put(
                    node,
                    Frame {
                        width: format.width,
                        height: format.height,
                        stride: stride as usize,
                        layout,
                        data: bytes[offset..end].to_vec(),
                    },
                );
            })
            .register()
            .map_err(|e| err("listening to a stream", &e))?;
        let mut params = [Pod::from_bytes(&bytes).ok_or("the format request is not a pod")?];
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(node),
                pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .map_err(|e| err("connecting a stream", &e))?;
        streams.push((stream, listener));
    }
    let _ = ready.send(Ok(()));
    main_loop.run();
    drop(streams);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, fill: u8) -> Frame {
        Frame {
            width,
            height,
            stride: width as usize * 4,
            layout: Layout::Bgrx,
            data: vec![fill; (width * height * 4) as usize],
        }
    }

    #[test]
    fn the_latest_frame_replaces_the_earlier_one() {
        let store = Store::default();
        assert!(store.latest(7, 2, 2).is_none(), "nothing has arrived");
        store.put(7, frame(2, 2, 1));
        store.put(7, frame(2, 2, 9));
        let (got, age) = store.latest(7, 2, 2).unwrap();
        assert_eq!(got.data[0], 9);
        assert!(age < std::time::Duration::from_secs(5));
    }

    #[test]
    fn a_frame_of_another_size_is_not_the_monitors_picture() {
        let store = Store::default();
        store.put(7, frame(2, 2, 1));
        assert!(store.latest(7, 4, 2).is_none());
        assert!(store.latest(7, 2, 4).is_none());
        assert!(store.latest(8, 2, 2).is_none(), "another stream");
    }

    #[test]
    fn the_store_is_shared_between_clones() {
        let store = Store::default();
        let other = store.clone();
        other.put(3, frame(1, 1, 5));
        assert_eq!(store.nodes(), vec![3]);
    }

    #[test]
    fn only_the_layouts_asked_for_are_known() {
        assert_eq!(layout_of(8), Some(Layout::Bgrx));
        assert_eq!(layout_of(12), Some(Layout::Bgra));
        assert_eq!(layout_of(7), Some(Layout::Rgbx));
        assert_eq!(layout_of(11), Some(Layout::Rgba));
        assert_eq!(layout_of(0), None);
        assert_eq!(layout_of(2), None, "I420 is not asked for");
    }
}
