use std::io::{BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use computer_use_core::{
    Capabilities, CaptureBackend, Error, InputBackend, KeyCombo, Monitor, MonitorReach,
    MouseButton, Point, PointerKind, Rect, Result,
};

use crate::client::{spawn_reader, Connection, Launcher};
use crate::{serve, Handler, SessionCapture, SessionInput};

fn caps() -> Capabilities {
    Capabilities {
        monitors: MonitorReach::All,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: false,
        pre_boot: false,
        needs_target_software: true,
    }
}

fn monitor(index: usize) -> Monitor {
    Monitor {
        index,
        name: format!("M{index}"),
        rect: Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        },
        scale_factor: 1.0,
        primary: index == 0,
    }
}

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&[0u8; 12], 2, 2, image::ExtendedColorType::Rgb8)
        .unwrap();
    out
}

use image::ImageEncoder;

type Log = Arc<Mutex<Vec<String>>>;

/// A helper that records what it is asked and can be told to misbehave.
struct Fake {
    log: Log,
    png: Vec<u8>,
}

impl Handler for Fake {
    fn start(&mut self) -> Result<Option<Capabilities>> {
        Ok(Some(caps()))
    }
    fn mouse_move(&mut self, to: Point) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("move {} {}", to.x, to.y));
        Ok(())
    }
    fn mouse_click(&mut self, button: MouseButton, count: u8) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("click {button:?} {count}"));
        if count == 9 {
            thread::sleep(Duration::from_secs(2));
        }
        Ok(())
    }
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("button {button:?} {pressed}"));
        Ok(())
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
        self.log.lock().unwrap().push(format!("scroll {dx} {dy}"));
        Ok(())
    }
    fn key(&mut self, combo: &KeyCombo) -> Result<()> {
        self.log.lock().unwrap().push(format!("key {combo}"));
        Ok(())
    }
    fn type_text(&mut self, text: &str) -> Result<()> {
        self.log.lock().unwrap().push(format!("type {text}"));
        match text {
            "refuse" => Err(Error::Blocked("not now".into())),
            "die" => panic!("the helper crashes"),
            _ => Ok(()),
        }
    }
    fn monitors(&mut self) -> Result<Vec<Monitor>> {
        Ok(vec![monitor(0), monitor(1)])
    }
    fn capture(&mut self, monitor: usize) -> Result<Vec<u8>> {
        self.log.lock().unwrap().push(format!("capture {monitor}"));
        Ok(self.png.clone())
    }
}

/// Runs the helper in a thread of this process, connected by pipes.
struct Pipes {
    log: Log,
    png: Vec<u8>,
    launches: Arc<AtomicUsize>,
}

impl Launcher for Pipes {
    fn launch(&self) -> Result<Connection> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let (requests_in, requests_out) = std::io::pipe().unwrap();
        let (answers_in, answers_out) = std::io::pipe().unwrap();
        let mut fake = Fake {
            log: self.log.clone(),
            png: self.png.clone(),
        };
        thread::spawn(move || {
            let _ = serve(BufReader::new(requests_in), answers_out, &mut fake);
        });
        Ok(Connection {
            writer: Box::new(requests_out),
            events: spawn_reader(BufReader::new(answers_in)),
            closer: None,
        })
    }
}

struct Rig {
    log: Log,
    launches: Arc<AtomicUsize>,
}

fn pipes(png: Vec<u8>) -> (Box<dyn Launcher>, Rig) {
    let log = Log::default();
    let launches = Arc::new(AtomicUsize::new(0));
    (
        Box::new(Pipes {
            log: log.clone(),
            png,
            launches: launches.clone(),
        }),
        Rig { log, launches },
    )
}

fn input() -> (SessionInput, Rig) {
    let (launcher, rig) = pipes(png());
    (SessionInput::with_launcher(launcher), rig)
}

fn lines(rig: &Rig) -> Vec<String> {
    rig.log.lock().unwrap().clone()
}

#[test]
fn input_operations_reach_the_helper_in_order() {
    let (input, rig) = input();
    input.mouse_move(Point { x: -5, y: 7 }).unwrap();
    input.mouse_click(MouseButton::Right, 2).unwrap();
    input.mouse_button(MouseButton::Left, true).unwrap();
    input.mouse_button(MouseButton::Left, false).unwrap();
    input.scroll(1, -3).unwrap();
    input.key(&"ctrl+shift+t".parse().unwrap()).unwrap();
    input.type_text("héllo \"quoted\"\n").unwrap();
    assert_eq!(
        lines(&rig),
        [
            "move -5 7",
            "click Right 2",
            "button Left true",
            "button Left false",
            "scroll 1 -3",
            "key ctrl+shift+t",
            "type héllo \"quoted\"\n",
        ]
    );
    assert_eq!(
        rig.launches.load(Ordering::SeqCst),
        1,
        "one helper serves every call"
    );
}

#[test]
fn capabilities_come_from_the_helper() {
    let (input, _) = input();
    assert_eq!(input.capabilities(), caps());
}

struct Failing;
impl Launcher for Failing {
    fn launch(&self) -> Result<Connection> {
        Err(Error::Backend("no such helper".into()))
    }
}

#[test]
fn without_a_helper_nothing_is_reachable() {
    let input = SessionInput::with_launcher(Box::new(Failing));
    let caps = input.capabilities();
    assert!(caps.ensure_reach(&monitor(0)).is_err(), "fails closed");
    let err = input.mouse_move(Point { x: 0, y: 0 }).unwrap_err();
    assert!(err.to_string().contains("no such helper"), "{err}");
}

/// A helper whose `hello` is refused, as `input-portal` does when the person cancels the permission dialog.
struct Declines;

impl Handler for Declines {
    fn start(&mut self) -> Result<Option<Capabilities>> {
        Err(Error::Backend(
            "the session was not approved: Portal request was cancelled".into(),
        ))
    }
}

struct DecliningPipes {
    launches: Arc<AtomicUsize>,
}

impl Launcher for DecliningPipes {
    fn launch(&self) -> Result<Connection> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let (requests_in, requests_out) = std::io::pipe().unwrap();
        let (answers_in, answers_out) = std::io::pipe().unwrap();
        thread::spawn(move || {
            let _ = serve(BufReader::new(requests_in), answers_out, &mut Declines);
        });
        Ok(Connection {
            writer: Box::new(requests_out),
            events: spawn_reader(BufReader::new(answers_in)),
            closer: None,
        })
    }
}

#[test]
fn a_helper_whose_hello_was_refused_gives_that_reason_and_is_not_asked_at_every_call() {
    // Measured on the real session: the person cancelled the dialog, and the model saw "cannot reach monitor 1" for
    // the first call and "send hello first" for the next ones, never that the session was not approved.
    let launches = Arc::new(AtomicUsize::new(0));
    let input = SessionInput::with_launcher(Box::new(DecliningPipes {
        launches: launches.clone(),
    }));
    assert!(input.unavailable().is_none(), "nothing has been tried yet");
    let caps = input.capabilities();
    assert!(caps.ensure_reach(&monitor(0)).is_err(), "fails closed");
    let why = input.unavailable().expect("the reason is kept");
    assert!(why.contains("was not approved"), "{why}");
    // every later call says why, and none of them is the helper's "send hello first"
    for _ in 0..3 {
        let err = input
            .mouse_move(Point { x: 1, y: 1 })
            .unwrap_err()
            .to_string();
        assert!(err.contains("was not approved"), "{err}");
        assert!(!err.contains("hello first"), "{err}");
    }
    let err = input.type_text("a").unwrap_err().to_string();
    assert!(err.contains("not started again"), "{err}");
    assert_eq!(
        launches.load(Ordering::SeqCst),
        1,
        "a refused helper is left alone for a while, so that the dialog does not open at every call"
    );
}

#[test]
fn a_helper_that_never_failed_has_nothing_to_say() {
    let (input, _) = input();
    input.mouse_move(Point { x: 1, y: 1 }).unwrap();
    assert!(input.unavailable().is_none());
}

#[test]
fn a_refusal_from_the_helper_keeps_the_helper() {
    let (input, rig) = input();
    let err = input.type_text("refuse").unwrap_err();
    assert!(
        matches!(err, Error::Blocked(ref m) if m == "not now"),
        "{err:?}"
    );
    input.mouse_move(Point { x: 1, y: 1 }).unwrap();
    assert_eq!(rig.launches.load(Ordering::SeqCst), 1);
}

#[test]
fn a_dead_helper_is_restarted_and_the_failed_operation_is_not_repeated() {
    let (input, rig) = input();
    input.mouse_move(Point { x: 1, y: 1 }).unwrap();
    assert!(input.type_text("die").is_err());
    input.mouse_move(Point { x: 2, y: 2 }).unwrap();
    assert_eq!(rig.launches.load(Ordering::SeqCst), 2);
    let sent = lines(&rig);
    assert_eq!(
        sent.iter().filter(|l| *l == "type die").count(),
        1,
        "{sent:?}"
    );
}

#[test]
fn a_helper_that_does_not_answer_is_dropped() {
    let (launcher, rig) = pipes(png());
    let input = SessionInput::with_launcher(launcher).timeout(Duration::from_millis(150));
    let err = input.mouse_click(MouseButton::Left, 9).unwrap_err();
    assert!(err.to_string().contains("did not answer"), "{err}");
    input.mouse_move(Point { x: 3, y: 3 }).unwrap();
    assert_eq!(
        rig.launches.load(Ordering::SeqCst),
        2,
        "a new helper after the timeout"
    );
}

/// A "helper" that answers `hello` with a protocol this server does not speak.
struct OldHelper;
impl Launcher for OldHelper {
    fn launch(&self) -> Result<Connection> {
        let (requests_in, requests_out) = std::io::pipe().unwrap();
        let (answers_in, mut answers_out) = std::io::pipe().unwrap();
        thread::spawn(move || {
            let mut first = String::new();
            let _ = std::io::BufRead::read_line(&mut BufReader::new(requests_in), &mut first);
            let _ = writeln!(answers_out, r#"{{"id":1,"ok":true,"protocol":99}}"#);
        });
        Ok(Connection {
            writer: Box::new(requests_out),
            events: spawn_reader(BufReader::new(answers_in)),
            closer: None,
        })
    }
}

#[test]
fn a_protocol_mismatch_is_an_error() {
    let input = SessionInput::with_launcher(Box::new(OldHelper));
    let err = input.mouse_move(Point { x: 0, y: 0 }).unwrap_err();
    assert!(err.to_string().contains("protocol"), "{err}");
}

#[test]
fn capture_lists_monitors_and_returns_the_png() {
    let (launcher, rig) = pipes(png());
    let capture = SessionCapture::with_launcher(launcher);
    let monitors = capture.monitors().unwrap();
    assert_eq!(monitors.len(), 2);
    let shot = capture.capture(1).unwrap();
    assert_eq!(shot.monitor.index, 1);
    assert_eq!((shot.size.width, shot.size.height), (2, 2));
    assert_eq!(shot.png, png());
    assert!(matches!(capture.capture(5), Err(Error::MonitorNotFound(5))));
    assert!(lines(&rig).contains(&"capture 1".to_string()));
}

#[test]
fn something_that_is_not_a_png_is_an_error() {
    let (launcher, _) = pipes(b"not a png at all".to_vec());
    let err = SessionCapture::with_launcher(launcher)
        .capture(0)
        .unwrap_err();
    assert!(err.to_string().contains("PNG"), "{err}");
}

#[test]
fn a_png_with_newlines_in_it_survives() {
    // The body is raw bytes after the answer line; it may contain anything, newlines included.
    let mut body = png();
    body.extend_from_slice(b"\n\n{\"id\":1}\n");
    let (launcher, _) = pipes(body.clone());
    let shot = SessionCapture::with_launcher(launcher).capture(0).unwrap();
    assert_eq!(shot.png, body);
}

// ---- the helper side, without a client ---------------------------------------------

fn ask(handler: &mut Fake, requests: &str) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    serve(requests.as_bytes(), &mut out, handler).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn fake() -> Fake {
    Fake {
        log: Log::default(),
        png: png(),
    }
}

#[test]
fn a_request_before_hello_is_refused() {
    let mut f = fake();
    let answers = ask(&mut f, "{\"id\":1,\"op\":\"move\",\"x\":1,\"y\":2}\n");
    assert_eq!(answers[0]["ok"], false);
    assert_eq!(answers[0]["error"]["code"], "invalid_argument");
    assert!(f.log.lock().unwrap().is_empty(), "nothing was acted on");
}

#[test]
fn garbage_and_bad_keys_are_answered_not_fatal() {
    let mut f = fake();
    let answers = ask(
        &mut f,
        "{\"id\":1,\"op\":\"hello\",\"protocol\":1}\nnot json\n{\"id\":3,\"op\":\"key\",\"combo\":\"ctrl+banana\"}\n{\"id\":4,\"op\":\"move\",\"x\":1,\"y\":2}\n",
    );
    assert_eq!(answers[0]["ok"], true);
    assert_eq!(answers[1]["ok"], false);
    assert_eq!(answers[2]["error"]["code"], "invalid_argument");
    assert_eq!(answers[3]["ok"], true, "the loop carries on");
}

#[test]
fn a_helper_without_input_support_refuses_input() {
    struct CaptureOnly;
    impl Handler for CaptureOnly {}
    let mut out = Vec::new();
    serve(
        "{\"id\":1,\"op\":\"hello\",\"protocol\":1}\n{\"id\":2,\"op\":\"scroll\",\"dx\":1,\"dy\":1}\n".as_bytes(),
        &mut out,
        &mut CaptureOnly,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\"unsupported\""), "{text}");
}
