//! One application's sound through PipeWire: a capture stream nothing is connected to by itself,
//! with a link from each of the application's playback streams (as obs-pipewire-audio-capture
//! does with a sink of its own; a port with several links gets their mix, so none is needed).
//! The application keeps playing where it played: links are added, nothing is moved.
//!
//! The same connection lists every playback stream (`AppStreams::list`), so the caller can say
//! which are the application's (`apps.rs`) and say again as streams come and go. The links are
//! passive (they keep no output awake) and end with the connection.
use super::apps::{wiring, PlaybackStream, Port};
use super::linux::{connect, format_pod, mono, no_pipewire, unavailable};
use super::{now_ms, Backend, Feed, Health};
use crate::{CaptureError, Result};
use pipewire as pw;
use pw::types::ObjectType;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const RATE: u32 = 48_000;
const TICK: Duration = Duration::from_millis(100);
/// Our own node; the pause code knows it by name too.
pub const NODE_NAME: &str = "kimochi-app-audio";

enum Order {
    Record(Vec<u32>),
    Stop,
}

/// The playback streams there are, and which of them are recorded.
#[derive(Clone)]
pub struct AppStreams {
    orders: pw::channel::Sender<Order>,
    listed: Arc<Listed>,
}

#[derive(Default)]
struct Listed {
    streams: Mutex<Vec<PlaybackStream>>,
    revision: AtomicU64,
}

impl AppStreams {
    /// Changes whenever `list` does.
    pub fn revision(&self) -> u64 {
        self.listed.revision.load(Ordering::Acquire)
    }
    pub fn list(&self) -> Vec<PlaybackStream> {
        self.listed.streams.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    /// Record exactly these nodes from now on.
    pub fn record(&self, nodes: Vec<u32>) {
        let _ = self.orders.send(Order::Record(nodes));
    }
}

pub(super) struct Stream {
    orders: pw::channel::Sender<Order>,
    thread: Option<JoinHandle<()>>,
}

impl Backend for Stream {
    fn source(&self) -> String {
        "The selected window's app (PipeWire)".into()
    }
    fn excludes_own_audio(&self) -> bool {
        true
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.orders.send(Order::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) fn start(feed: Feed, health: Arc<Health>) -> Result<(Stream, AppStreams)> {
    let (ready_tx, ready_rx) = mpsc::channel();
    let (orders, inbox) = pw::channel::channel();
    let listed = Arc::new(Listed::default());
    let theirs = listed.clone();
    let thread = std::thread::Builder::new()
        .name("kimochi-app-audio".into())
        .spawn(move || {
            if let Err(e) = run(feed, health, theirs, inbox, &ready_tx) {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| CaptureError::new("native", e))?;
    let started =
        ready_rx.recv().unwrap_or_else(|_| Err(CaptureError::new("native", "The PipeWire audio thread stopped.")));
    if let Err(e) = started {
        let _ = thread.join();
        return Err(e);
    }
    Ok((Stream { orders: orders.clone(), thread: Some(thread) }, AppStreams { orders, listed }))
}

type Props = BTreeMap<String, String>;

/// The part of PipeWire's graph that matters here.
#[derive(Default)]
struct Graph {
    clients: BTreeMap<u32, Props>,
    /// `Stream/Output/Audio` nodes.
    nodes: BTreeMap<u32, Props>,
    /// Every port: (node, is an output, port).
    ports: BTreeMap<u32, (u32, bool, Port)>,
    /// The nodes to record.
    wanted: Vec<u32>,
    /// Our links, by (output port, input port).
    links: BTreeMap<(u32, u32), pw::link::Link>,
}

const CLIENT_KEYS: &[&str] = &[
    "client.api",
    "pipewire.sec.pid",
    "application.process.id",
    "application.name",
    "application.id",
    "application.process.binary",
    "pipewire.access.portal.app_id",
];

/// What PipeWire says about the stream `node`, its client's properties standing in for those it
/// does not have (a native client's streams carry none of them).
fn playback(node: u32, props: &Props, clients: &BTreeMap<u32, Props>) -> PlaybackStream {
    let client = props.get("client.id").and_then(|id| clients.get(&id.parse().ok()?));
    let text = |key: &str| {
        let filled = |p: &Props| p.get(key).filter(|v| !v.is_empty()).cloned();
        filled(props).or_else(|| filled(client?))
    };
    let number = |key: &str| text(key)?.parse().ok();
    let names = ["application.name", "application.id", "application.process.binary", "node.name"];
    PlaybackStream {
        node,
        pulse: text("client.api").as_deref() == Some("pipewire-pulse"),
        socket_pid: number("pipewire.sec.pid"),
        declared_pid: number("application.process.id"),
        flatpak: text("pipewire.access.portal.app_id"),
        instance: text("pipewire.access.portal.instance_id"),
        names: names.into_iter().filter_map(text).collect(),
    }
}

impl Graph {
    fn publish(&self, listed: &Listed) {
        let now: Vec<PlaybackStream> = self.nodes.iter().map(|(id, p)| playback(*id, p, &self.clients)).collect();
        let mut streams = listed.streams.lock().unwrap_or_else(|p| p.into_inner());
        if *streams != now {
            *streams = now;
            listed.revision.fetch_add(1, Ordering::Release);
        }
    }

    fn ports_of(&self, node: u32, output: bool) -> Vec<Port> {
        self.ports.values().filter(|(n, o, _)| *n == node && *o == output).map(|(_, _, p)| p.clone()).collect()
    }

    /// Make the links the wanted streams need and drop the others.
    fn relink(&mut self, core: &pw::core::Core, own: u32) {
        let inputs = self.ports_of(own, false);
        let wires: BTreeMap<(u32, u32), u32> = self
            .wanted
            .iter()
            .flat_map(|node| wiring(&self.ports_of(*node, true), &inputs).into_iter().map(|wire| (wire, *node)))
            .collect();
        // Dropping a link's proxy does not remove the link: the server is told.
        let gone: Vec<_> = self.links.keys().filter(|wire| !wires.contains_key(*wire)).copied().collect();
        for wire in gone {
            if let Some(link) = self.links.remove(&wire) {
                // Unless it went with its stream.
                if self.ports.contains_key(&wire.0) {
                    let _ = core.destroy_object(link);
                }
            }
        }
        for ((output, input), node) in wires {
            if self.links.contains_key(&(output, input)) {
                continue;
            }
            let made = core.create_object::<pw::link::Link>(
                "link-factory",
                &pw::properties::properties! {
                    *pw::keys::LINK_OUTPUT_NODE => node.to_string(),
                    *pw::keys::LINK_OUTPUT_PORT => output.to_string(),
                    *pw::keys::LINK_INPUT_NODE => own.to_string(),
                    *pw::keys::LINK_INPUT_PORT => input.to_string(),
                    *pw::keys::LINK_PASSIVE => "true",
                    *pw::keys::OBJECT_LINGER => "false",
                },
            );
            match made {
                Ok(link) => drop(self.links.insert((output, input), link)),
                Err(e) => eprintln!("[audio] PipeWire would not link node {node}: {e}"),
            }
        }
    }
}

struct Shared {
    feed: Feed,
    health: Arc<Health>,
    rate: u32,
    channels: usize,
}

/// A bound client or node, for its properties.
type Bound = (Box<dyn std::any::Any>, Box<dyn std::any::Any>);

fn run(
    feed: Feed,
    health: Arc<Health>,
    listed: Arc<Listed>,
    inbox: pw::channel::Receiver<Order>,
    ready: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    let (mainloop, core) = connect()?;
    let shared = Rc::new(RefCell::new(Shared { feed, health: health.clone(), rate: 0, channels: 0 }));
    let weak = mainloop.downgrade();
    let quit = Rc::new(move || {
        if let Some(mainloop) = weak.upgrade() {
            mainloop.quit();
        }
    });
    let _core_listener = core
        .add_listener_local()
        .error({
            let (health, quit) = (health.clone(), quit.clone());
            move |id, _seq, res, message| {
                // Anything else is about one object, such as a link whose stream has just ended.
                if id == pw::core::PW_ID_CORE && res == -libc::EPIPE {
                    health.end(format!("The connection to PipeWire was lost: {message}"));
                    quit();
                }
            }
        })
        .register();

    let stream = pw::stream::StreamRc::new(
        core.clone(),
        NODE_NAME,
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::NODE_NAME => NODE_NAME,
            *pw::keys::NODE_DESCRIPTION => "Kimochi sentence audio (one app)",
            *pw::keys::APP_NAME => "Kimochi",
        },
    )
    .map_err(|e| CaptureError::new("native", format!("PipeWire refused the audio stream: {e}")))?;
    let _listener = stream
        .add_local_listener_with_user_data(shared.clone())
        .state_changed({
            let quit = quit.clone();
            move |_, shared, old, new| {
                use pw::stream::StreamState as S;
                let why = match &new {
                    S::Error(e) => format!("PipeWire: {e}"),
                    S::Unconnected if !matches!(old, S::Unconnected) => "PipeWire closed the audio stream.".into(),
                    _ => return,
                };
                shared.borrow().health.end(why);
                quit();
            }
        })
        .param_changed(|_, shared, id, param| {
            if let Some((rate, channels)) = super::linux::agreed_format(id, param) {
                let mut shared = shared.borrow_mut();
                (shared.rate, shared.channels) = (rate, channels);
            }
        })
        .process(|stream, shared| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let mut shared = shared.borrow_mut();
            let (rate, channels) = (shared.rate, shared.channels);
            if !mono(&mut buffer, &mut shared.feed, rate, channels) {
                shared.health.dropped_chunks.fetch_add(1, Ordering::Relaxed);
            }
        })
        .register()
        .map_err(|e| CaptureError::new("native", e.to_string()))?;
    let format = format_pod(Some(RATE)).ok_or_else(|| CaptureError::new("native", "invalid audio format"))?;
    let format = pw::spa::pod::Pod::from_bytes(&format)
        .ok_or_else(|| CaptureError::new("native", "invalid audio format pod"))?;
    // Not AUTOCONNECT: the session manager would connect it to the microphone.
    stream
        .connect(pw::spa::utils::Direction::Input, None, pw::stream::StreamFlags::MAP_BUFFERS, &mut [format])
        .map_err(|e| CaptureError::new("native", format!("PipeWire would not connect the audio stream: {e}")))?;

    let graph = Rc::new(RefCell::new(Graph::default()));
    let bound: Rc<RefCell<BTreeMap<u32, Bound>>> = Rc::default();
    let registry = core.get_registry_rc().map_err(no_pipewire)?;
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let (graph, bound, listed) = (graph.clone(), bound.clone(), listed.clone());
            let registry = registry.downgrade();
            move |object| {
                let get = |key: &str| object.props.and_then(|p| p.get(key)).map(str::to_owned);
                let id = object.id;
                match object.type_ {
                    ObjectType::Client => {
                        let Some(registry) = registry.upgrade() else { return };
                        let Ok(client) = registry.bind::<pw::client::Client, _>(object) else { return };
                        let (graph, listed) = (graph.clone(), listed.clone());
                        let listener = client
                            .add_listener_local()
                            .info(move |info| {
                                if !info.change_mask().contains(pw::client::ClientChangeMask::PROPS) {
                                    return;
                                }
                                let Some(dict) = info.props() else { return };
                                let props = CLIENT_KEYS
                                    .iter()
                                    .filter_map(|k| Some(((*k).to_string(), dict.get(k)?.to_string())))
                                    .collect();
                                let mut graph = graph.borrow_mut();
                                graph.clients.insert(id, props);
                                graph.publish(&listed);
                            })
                            .register();
                        bound.borrow_mut().insert(id, (Box::new(listener), Box::new(client)));
                    }
                    ObjectType::Node if get("media.class").as_deref() == Some("Stream/Output/Audio") => {
                        let Some(registry) = registry.upgrade() else { return };
                        let Ok(node) = registry.bind::<pw::node::Node, _>(object) else { return };
                        let (graph, listed) = (graph.clone(), listed.clone());
                        let listener = node
                            .add_listener_local()
                            .info(move |info| {
                                // Without it (a stream that started or stopped) there are no properties.
                                if !info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
                                    return;
                                }
                                let Some(dict) = info.props() else { return };
                                let props = dict.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
                                let mut graph = graph.borrow_mut();
                                graph.nodes.insert(id, props);
                                graph.publish(&listed);
                            })
                            .register();
                        bound.borrow_mut().insert(id, (Box::new(listener), Box::new(node)));
                    }
                    ObjectType::Port => {
                        let Some(node) = get("node.id").and_then(|n| n.parse().ok()) else { return };
                        if get("port.monitor").as_deref() == Some("true") {
                            return;
                        }
                        let output = get("port.direction").as_deref() == Some("out");
                        let channel = get("audio.channel").unwrap_or_default();
                        graph.borrow_mut().ports.insert(id, (node, output, Port { id, channel }));
                    }
                    _ => {}
                }
            }
        })
        .global_remove({
            let (graph, bound, listed) = (graph.clone(), bound.clone(), listed.clone());
            move |id| {
                let mut graph = graph.borrow_mut();
                graph.clients.remove(&id);
                graph.ports.remove(&id);
                if graph.nodes.remove(&id).is_some() {
                    graph.publish(&listed);
                }
                // Not from inside one of its own events: this is the registry's.
                let gone = bound.borrow_mut().remove(&id);
                drop(gone);
            }
        })
        .register();

    // Links follow the ports, which come after their node, a few at a time.
    let timer = mainloop.loop_().add_timer({
        let (graph, shared) = (graph.clone(), shared.clone());
        let (core, stream) = (core.clone(), stream.clone());
        move |_| {
            graph.borrow_mut().relink(&core, stream.node_id());
            shared.borrow_mut().feed.pad_silence(now_ms());
        }
    });
    let _ = timer.update_timer(Some(TICK), Some(TICK));
    let _orders = inbox.attach(mainloop.loop_(), {
        let (graph, core, stream) = (graph.clone(), core.clone(), stream.clone());
        move |order| match order {
            Order::Record(nodes) => {
                let mut graph = graph.borrow_mut();
                graph.wanted = nodes;
                graph.relink(&core, stream.node_id());
            }
            Order::Stop => quit(),
        }
    });
    shared.borrow_mut().feed.begin(now_ms(), RATE);
    ready.send(Ok(())).map_err(unavailable)?;
    mainloop.run();
    let _ = stream.disconnect();
    Ok(())
}
