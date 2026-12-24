import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import vm from 'node:vm'
import { load } from './load.mjs'
const { installGnomeOverlay } = await load('gnome-overlay.js')

const source =
  (await readFile(new URL('../src-tauri/gnome-extension/implementation.js', import.meta.url), 'utf8'))
    .replace(
      "import * as Config from 'resource:///org/gnome/shell/misc/config.js';\n",
      "const Config = {PACKAGE_VERSION: '46.0'};\n"
    )
    .replace(/^import .*;\n/gm, '')
    .replace('export default class', 'class') + '\nKimochiOverlay'
function shellFixture() {
  const signals = [],
    actors = []
  // What a fresh pick finds under the pointer. The stage and Clutter have only what GNOME 46 to 51
  // share: a call that one of those releases dropped throws here, as it does there.
  const stage = {
    fresh: null,
    get_actor_at_pos() {
      return this.fresh
    }
  }
  const context = {
    Extension: class {},
    global: { get_window_actors: () => actors, get_pointer: () => [20, 30, 0], stage },
    Shell: { WindowTracker: { get_default: () => ({ get_window_app: () => null }) } },
    GLib: {
      get_monotonic_time: () => 100,
      Variant: class {
        constructor(_type, value) {
          this.value = value
        }
      }
    },
    Clutter: {
      ModifierType: {
        BUTTON1_MASK: 1,
        BUTTON2_MASK: 256,
        BUTTON3_MASK: 512,
        SHIFT_MASK: 2,
        CONTROL_MASK: 4,
        MOD1_MASK: 8,
        SUPER_MASK: 16
      },
      PickMode: { REACTIVE: 1 }
    },
    Main: {
      overview: { visible: false },
      sessionMode: { isLocked: false, isGreeter: false },
      wm: { skipNextEffect() {} },
      layoutManager: { monitors: [{ x: 0, y: 0, width: 1000, height: 800 }] }
    }
  }
  const Overlay = vm.runInNewContext(source, context),
    o = new Overlay()
  o._words = [{}]
  o._controlVisible = () => true
  o._bus = { emit_signal: (name, value) => signals.push({ name, payload: JSON.parse(value.value[0]) }) }
  return { o, context, signals, actors, stage }
}
test('shared annotations hide for capture, crop, overview, lock, and an inactive or resized linked source', () => {
  const { o, context } = shellFixture()
  o._surface = { sourceKind: 'window', sourceId: 'portal:window:1', rect: { x: 0, y: 0, width: 1000, height: 800 } }
  o._trackedVisible = true
  o._trackedStatus = () => ({ sourceId: 'portal:window:1', bounds: { x: 10, y: 20, width: 400, height: 300 } })
  assert.equal(o._surfaceState().visible, true)
  for (const key of ['_suspended', '_crop', '_pick']) {
    o[key] = true
    assert.equal(o._surfaceState().visible, false)
    o[key] = false
  }
  context.Main.overview.visible = true
  assert.equal(o._surfaceState().visible, false)
  context.Main.overview.visible = false
  context.Main.sessionMode.isLocked = true
  assert.equal(o._surfaceState().visible, false)
  context.Main.sessionMode.isLocked = false
  o._trackedVisible = false
  assert.equal(o._surfaceState().visible, false)
  o._trackedVisible = true
  o._trackedStatus = () => null
  assert.equal(o._surfaceState().visible, false)
})
test('a shared surface rejects foreign ownership and has no fullscreen input or keyboard grab', () => {
  const { o } = shellFixture()
  o._surface = { owner: ':1.2' }
  const inv = {
    get_sender: () => ':1.3',
    return_dbus_error(_name, message) {
      this.error = message
    }
  }
  o.SurfaceAsync([JSON.stringify({ operation: 'close' })], inv)
  assert.match(inv.error, /Another client/)
  assert.equal(o._surface.owner, ':1.2')
})
test('GNOME46 Status needs no private AltTab helper and reports an idle extension safely', () => {
  const { o, context } = shellFixture()
  context.global.display = { focus_window: null }
  context.Main.layoutManager.getWorkAreaForMonitor = () => ({ x: 0, y: 0, width: 1000, height: 800 })
  o._words = []
  o._group = { get_paint_visibility: () => false }
  o.metadata = { revision: 'test' }
  const status = JSON.parse(o.Status())
  assert.equal(status.protocol, 1)
  assert.equal(status.words, 0)
  assert.equal(status.painted, false)
  assert.equal(status.windowPolicy, true)
})
test('surface synchronization only places the leased own window, preserves game focus, and stops repeating unchanged pointer samples', () => {
  const { o, actors, signals } = shellFixture()
  let raised = 0,
    moved = 0,
    above = false
  const actor = { remove_all_transitions() {}, set_scale() {}, set_translation() {}, get_children: () => [] }
  const win = {
    get_pid: () => 8,
    get_title: () => 'Kimochi · overlay',
    get_compositor_private: () => actor,
    connect: () => 1,
    disconnect() {},
    notify() {},
    get_frame_rect: () => ({ x: 0, y: 0, width: 1000, height: 800 }),
    is_above: () => above,
    is_override_redirect: () => false,
    make_above() {
      above = true
      raised++
    },
    move_resize_frame() {
      moved++
    },
    activate() {
      assert.fail('passive annotations must never activate')
    }
  }
  actors.push({ meta_window: { get_pid: () => 99, get_title: () => 'Kimochi · overlay' } }, { meta_window: win })
  o._surface = {
    owner: ':1.2',
    pid: 8,
    sourceKind: 'screen',
    sourceId: 'portal:display:1',
    rect: { x: 0, y: 0, width: 1000, height: 800 },
    updated: 100
  }
  for (let i = 0; i < 100; i++) o._syncSurface()
  assert.equal(o._surface.window, win)
  assert.equal(actor.visible, true)
  assert.equal(raised, 1)
  assert.equal(moved, 0)
  assert.equal(signals.length, 1)
  assert.equal(signals[0].name, 'Pointer')
  assert.equal(signals[0].payload.over, true)
  o._suspended = true
  o._syncSurface()
  assert.equal(actor.visible, false)
  assert.equal(signals.at(-1).payload.over, false)
  let hidden = 0
  actor.hide = () => hidden++
  o._finishSurface()
  assert.equal(hidden, 1)
  assert.equal(o._surface, null)
})
test('constrained GNOME surface origin agrees with pointer and native input geometry without a placement loop', () => {
  const { o, actors, signals, context } = shellFixture()
  let moves = 0
  const frame = { x: 0, y: 32, width: 1000, height: 800 }
  const actor = { remove_all_transitions() {}, set_scale() {}, set_translation() {}, get_children: () => [] }
  const win = {
    get_pid: () => 8,
    get_title: () => 'Kimochi · overlay',
    get_compositor_private: () => actor,
    connect: () => 1,
    disconnect() {},
    notify() {},
    get_frame_rect: () => frame,
    is_above: () => true,
    is_override_redirect: () => false,
    move_resize_frame() {
      moves++
    }
  }
  actors.push({ meta_window: win })
  o._surface = {
    owner: ':1.2',
    pid: 8,
    sourceKind: 'screen',
    sourceId: 'portal:display:1',
    rect: { x: 0, y: 0, width: 1000, height: 800 },
    updated: 100
  }
  for (let i = 0; i < 100; i++) o._syncSurface()
  assert.equal(moves, 1, 'Mutter constraints must not cause 50 placement requests per second')
  assert.equal(signals[0].payload.origin.y, 32)
  assert.equal(signals[0].payload.bounds.y, 0, 'screen capture bounds do not move with the overlay')
  const invocation = {
    get_sender: () => ':1.2',
    return_value(v) {
      this.rect = JSON.parse(v.value[0])
    },
    return_dbus_error(_n, error) {
      assert.fail(error)
    }
  }
  context.Gio = { DBus: { session: { call_sync: () => ({ deep_unpack: () => [8] }) } }, DBusCallFlags: { NONE: 0 } }
  context.GLib.VariantType = class {}
  o.OwnWindowAsync([JSON.stringify({ label: 'overlay' })], invocation)
  assert.equal(invocation.rect.y, 32, 'input shape origin agrees with DOM and pointer origin')
  o._surface.rect = { x: 0, y: 0, width: 1200, height: 800 }
  o._syncSurface()
  assert.equal(moves, 2, 'a changed monitor allocation is placed once again')
})
test('linked source stays visible beside Kimochi, but hides when covered, inactive or minimized', () => {
  const { o, context, actors } = shellFixture()
  const rect = { x: 500, y: 100, width: 400, height: 300 }
  const source = {
    get_compositor_private: () => ({ get_paint_visibility: () => true, get_resource_scale: () => 1 }),
    get_pid: () => 99,
    get_stable_sequence: () => 7,
    get_buffer_rect: () => rect,
    showing_on_its_workspace: () => true,
    get_gtk_application_id: () => null,
    get_id: () => 9,
    get_title: () => 'Source',
    minimized: false
  }
  context.Shell = { WindowTracker: { get_default: () => ({ get_window_app: () => null }) } }
  context.global.display = { focus_window: source }
  o._tracked = { window: source, sequence: 7, sourceId: 'portal:window:1', pid: 8 }
  assert.equal(o._trackedStatus().visible, true)
  const app = {
    get_pid: () => 8,
    get_title: () => 'Kimochi · log',
    is_above: () => false,
    minimized: false,
    showing_on_its_workspace: () => true,
    get_compositor_private: () => ({ get_paint_visibility: () => true }),
    get_frame_rect: () => ({ x: 0, y: 0, width: 450, height: 800 })
  }
  actors.push({ meta_window: app })
  o._coverage = { sourceId: 'portal:window:1', bounds: rect, rects: [{ x: 800, y: 300, width: 50, height: 30 }] }
  context.global.display.focus_window = app
  assert.equal(o._trackedStatus().visible, true)
  app.get_frame_rect = () => ({ x: 600, y: 200, width: 100, height: 50 })
  assert.equal(o._trackedStatus().visible, true, 'overlapping the source away from its text stays visible')
  app.get_frame_rect = () => ({ x: 800, y: 300, width: 100, height: 50 })
  assert.equal(o._trackedStatus().visible, false)
  o._words = []
  assert.equal(o._trackedStatus().visible, false, 'hidden text retains coverage geometry')
  app.get_pid = () => 99
  app.get_frame_rect = () => ({ x: 0, y: 0, width: 450, height: 800 })
  assert.equal(o._trackedStatus().visible, false)
  context.global.display.focus_window = source
  source.minimized = true
  assert.equal(o._trackedStatus().visible, false)
})
test('GNOME panel pins apply once to the caller window, survive repeated requests and release cleanly', () => {
  const { o, context, actors } = shellFixture()
  let raised = 0,
    lowered = 0,
    above = false
  const win = {
    get_pid: () => 8,
    get_title: () => 'Kimochi · log',
    is_above: () => above,
    is_override_redirect: () => false,
    get_compositor_private: () => ({ get_paint_visibility: () => true }),
    make_above() {
      above = true
      raised++
    },
    unmake_above() {
      above = false
      lowered++
    }
  }
  actors.push({ meta_window: win })
  o._pins = new Map()
  context.Gio = {
    DBus: { session: { call_sync: () => ({ deep_unpack: () => [8] }) } },
    DBusCallFlags: { NONE: 0 },
    BusNameWatcherFlags: { NONE: 0 },
    bus_watch_name_on_connection: () => 1,
    bus_unwatch_name() {}
  }
  context.GLib.VariantType = class {}
  const inv = {
    get_sender: () => ':1.2',
    return_value() {},
    return_dbus_error(_n, error) {
      this.error = error
    }
  }
  for (let n = 0; n < 20; n++) o.OwnWindowAsync([JSON.stringify({ label: 'log', pinned: true })], inv)
  assert.equal(inv.error, undefined)
  assert.equal(raised, 1)
  assert.equal(lowered, 0)
  o.OwnWindowAsync([JSON.stringify({ label: 'overlay', pinned: true })], inv)
  assert.match(inv.error, /ordinary own panels/)
  o.OwnWindowAsync([JSON.stringify({ label: 'log', pinned: false })], inv)
  assert.equal(lowered, 1)
  assert.equal(o._pins.size, 0)
  context.Gio.DBus.session.call_sync = () => ({ deep_unpack: () => [99] })
  o.OwnWindowAsync([JSON.stringify({ label: 'log', pinned: true })], inv)
  assert.equal(raised, 1, 'another process cannot pin this window by copying its title')
})
test('passive window list filters exclude only the leased surface and restore on cleanup', () => {
  const { o, context } = shellFixture()
  let unmanaged,
    changes = 0
  const ordinary = { title: 'Reader' },
    win = {
      skip_taskbar: false,
      skipTaskbar: false,
      connect(_name, callback) {
        unmanaged = callback
        return 1
      },
      disconnect() {},
      notify() {}
    }
  const app = {
    get_windows: () => [ordinary, win],
    emit() {
      changes++
    }
  }
  const original = app.get_windows
  context.Shell.WindowTracker.get_default = () => ({ get_window_app: () => app })
  o._hideFromWindowLists(win)
  assert.equal(win.skip_taskbar, true)
  assert.equal(win.skipTaskbar, true)
  assert.deepEqual(app.get_windows(), [ordinary])
  assert.equal(changes, 0)
  o._hideFromWindowLists(win)
  assert.equal(changes, 0, 'filtering never synthesizes native application signals')
  unmanaged()
  assert.equal(win.skip_taskbar, false)
  assert.equal(win.skipTaskbar, false)
  assert.equal(app.get_windows, original)
  assert.equal(app.get_windows().length, 2)
  assert.equal(o._passiveWindows.size, 0)
  assert.equal(o._passiveApps.size, 0)
})
test('passive filtering never corrupts GNOME46 native interesting-window accounting', () => {
  const { o, context } = shellFixture()
  let unmanaged,
    nativeCount = 2,
    nativeSignals = 0
  // GNOME46's C notify handler increments for FALSE, decrements for TRUE.
  // A JS property shadow does not change meta_window_is_skip_taskbar().
  const ordinary = {},
    win = {
      skip_taskbar: false,
      skipTaskbar: false,
      connect(_name, callback) {
        unmanaged = callback
        return 1
      },
      disconnect() {},
      notify() {
        nativeCount++
      }
    }
  const app = {
    get_windows: () => [ordinary, win],
    emit() {
      nativeSignals++
    }
  }
  context.Shell.WindowTracker.get_default = () => ({ get_window_app: () => app })
  for (let n = 0; n < 3; n++) {
    o._hideFromWindowLists(win)
    unmanaged()
    assert.equal(
      nativeCount,
      2,
      'fake property notifications inflate the C counter while native skip-taskbar stays FALSE'
    )
  }
  nativeCount-- // Native removal of the annotation window.
  nativeCount-- // Native removal of the final ordinary window.
  const stillRunning = nativeCount !== 0
  const runningState = null // GNOME frees this when the native window list empties.
  assert.equal(stillRunning, false, 'RUNNING with freed state is unsafe in shell_app_compare')
  assert.equal(runningState, null)
  assert.equal(nativeSignals, 0)
})
test('GNOME uses the shared renderer with intact OCR segments, grouping, opacity, and live desktop bounds', async () => {
  const savedWindow = globalThis.window,
    savedInterval = globalThis.setInterval
  const calls = [],
    renders = []
  const bounds = { x: 50, y: 60, width: 500, height: 400 },
    monitor = { x: 0, y: 0, width: 1000, height: 800 }
  const annotation = {
    description: '日本語',
    granularity: 'line',
    segments: [
      { text: '日本', bbox: [0, 0, 80, 30] },
      { text: '語', bbox: [80, 0, 110, 30] }
    ],
    boundingPoly: {
      vertices: [
        { x: 10, y: 10 },
        { x: 120, y: 40 }
      ]
    }
  }
  const state = {
    geometry: {},
    info: {
      source_id: 'portal:window:1',
      source_bounds: bounds,
      full_width: 1000,
      full_height: 800,
      crop_pixels: [0, 0]
    },
    annotations: [annotation],
    appliedScanId: 1,
    scanning: false
  }
  const status = {
    available: true,
    sharedOverlay: true,
    monitors: [monitor],
    tracked: { sourceId: state.info.source_id, bounds, visible: true }
  }
  globalThis.window = {
    __KIMOCHI_PLATFORM__: { os: 'linux' },
    __TAURI__: {
      core: {
        invoke: async (_cmd, { operation, payload }) => {
          calls.push({ operation, payload })
          if (operation === 'status') return status
          if (operation === 'surface') return { rect: monitor, visible: status.tracked.visible }
          return {}
        }
      }
    }
  }
  globalThis.setInterval = () => 0
  try {
    const renderer = {
      clear(options) {
        calls.push({ operation: 'renderer-clear', fade: Boolean(options?.fade) })
      },
      render: (args) => renders.push(args)
    }
    const bridge = await installGnomeOverlay(
      {},
      state,
      () => true,
      () => {},
      { renderer, setting: (key) => ({ textOverlayGrouping: true, overlayOpacity: 0.6 })[key], settleMs: 5 }
    )
    await bridge.update()
    assert.equal(bridge.shared, true)
    assert.equal(renders[0].annotations[0], annotation)
    assert.deepEqual(renders[0].annotations[0].segments, annotation.segments)
    assert.equal(renders[0].grouping, true)
    assert.equal(renders[0].opacity, 0.6)
    assert.equal(renders[0].bounds, bounds)
    // A drag: the text fades out where it was, stays out while the window moves, and comes back
    // once, at the window's new place, after it has been still.
    const before = renders.length
    const moved = { ...bounds, x: 80, y: 90 }
    bridge.pointer({
      sourceId: state.info.source_id,
      origin: monitor,
      bounds: { ...bounds, x: 70, y: 80 },
      visible: true
    })
    bridge.pointer({ sourceId: state.info.source_id, origin: monitor, bounds: moved, visible: true })
    assert.equal(renders.length, before, 'no jumps while the window moves')
    assert.equal(calls.filter((c) => c.operation === 'renderer-clear' && c.fade).length, 1, 'one fade out')
    status.tracked.bounds = moved
    const presents = () => calls.filter((c) => c.operation === 'present').length,
      presented = presents()
    await bridge.update()
    assert.equal(renders.length, before)
    assert.equal(presents(), presented, 'a publication meanwhile waits too')
    // Still held: a drag that paused. Text comes back only once the button is up.
    bridge.pointer({ sourceId: state.info.source_id, origin: monitor, bounds: moved, visible: true, down: true })
    await new Promise((resolve) => setTimeout(resolve, 30))
    assert.equal(renders.length, before, 'not mid-drag')
    bridge.pointer({ sourceId: state.info.source_id, origin: monitor, bounds: moved, visible: true, down: false })
    await new Promise((resolve) => setTimeout(resolve, 30))
    assert.ok(renders.length > before)
    for (const r of renders.slice(before)) assert.deepEqual(r.bounds, moved)
    assert.equal(presents(), presented + 1, 'published again where it stopped')
    // A drag that starts while a publication is in flight: the Shell refuses bounds that just went
    // stale. The surface stays (closing it blinked all the text off and on); the next tick retries.
    const invoke = globalThis.window.__TAURI__.core.invoke
    globalThis.window.__TAURI__.core.invoke = async (cmd, args) => {
      if (args.operation === 'present') {
        calls.push(args)
        throw new Error(
          'dev.kimochi.GnomeOverlay.InvalidAnnotations: Window annotations require the explicitly linked live source and current bounds'
        )
      }
      return invoke(cmd, args)
    }
    const closes = () => calls.filter((c) => c.operation === 'surface' && c.payload.operation === 'close').length,
      closed = closes()
    await bridge.update()
    assert.equal(closes(), closed)
    assert.equal(bridge.shared, true)
    globalThis.window.__TAURI__.core.invoke = invoke
    status.tracked.bounds = bounds
    const count = renders.length
    bridge.pointer({ sourceId: 'portal:window:99', origin: monitor, bounds, visible: true })
    assert.equal(renders.length, count)
    await bridge.pause()
    assert.equal(bridge.shared, false)
    assert.ok(calls.some((c) => c.operation === 'surface' && c.payload.operation === 'close'))
    status.tracked.visible = false
    status.tracked.covered = true
    const rendered = renders.length
    await bridge.update()
    assert.equal(bridge.shared, true, 'covered text keeps its lease and geometry without a hide/show loop')
    assert.equal(renders.length, rendered, 'covered text does not briefly paint on each heartbeat')
    assert.deepEqual(calls.findLast((c) => c.operation === 'present').payload.textRects, [
      { x: 55, y: 65, width: 55, height: 15 }
    ])
    status.tracked.bounds = { ...bounds, width: 503 }
    await bridge.update()
    assert.equal(bridge.shared, false, 'a resized source cannot reuse stale capture geometry')
  } finally {
    globalThis.window = savedWindow
    globalThis.setInterval = savedInterval
  }
})

test('GNOME popup transport waits for backend forwarding and relays native dictionary ports exactly once', async () => {
  const { installGnomePopupTransport } = await load('gnome-popup-transport.js')
  const packets = [],
    opened = [],
    messages = [],
    disconnects = []
  let receiver,
    seq = 0,
    backendReady = false,
    shutdown
  const owner = { ports: new Set(), events: { onConnect: { emit: (p) => opened.push(p) } } }
  const win = {
    __KIMOCHI_PLATFORM__: { os: 'linux' },
    __kimochiFrameBands: { 'popup-host': 3000 },
    __kimochiFrameBandSize: 1000,
    addEventListener(_name, handler) {
      shutdown = handler
    },
    __TAURI__: {
      core: {
        invoke: async (command, args) => {
          if (command === 'gnome_overlay') return { available: true, sharedOverlay: true, desktopPopup: true }
          if (command === 'window_bounds') return { x: 10, y: 20 }
          packets.push(args)
          if (args.payload.kind === 'ping') {
            assert.equal(
              backendReady,
              true,
              'backend requests and readiness broadcasts must be enabled before waiting for the host'
            )
            receiver({
              payload: {
                from: 'popup-host',
                to: 'overlay',
                seq: ++seq,
                payload: { kind: 'pong', id: args.payload.id, ready: true }
              }
            })
          }
        }
      },
      event: {
        listen: async (_name, handler) => {
          receiver = handler
          return () => {}
        }
      }
    }
  }
  const hub = { select: (_tab, frame) => (frame === 0 ? [owner] : []) }
  const remote = await installGnomePopupTransport(win, hub, () => {
    backendReady = true
  })
  assert.equal(remote.frameId, 3000)
  assert.deepEqual(await remote.offset(), [10, 20])
  const port = hub.connectRemote({
    frameId: 3000,
    name: JSON.stringify({ name: 'cross-frame-communication-port', otherTabId: 1, otherFrameId: 0 }),
    owner
  })
  port.onMessage.addListener((data) => messages.push(data))
  port.onDisconnect.addListener(() => disconnects.push(true))
  port.postMessage({ type: 'invoke', id: 1 })
  await new Promise((resolve) => setImmediate(resolve))
  const start = packets.find((p) => p.payload.kind === 'port-open')
  assert.equal(start.payload.fromFrameId, 0)
  assert.equal(start.payload.fromWindow, 'overlay')
  const packet = {
    from: 'popup-host',
    to: 'overlay',
    seq: ++seq,
    payload: { kind: 'port-message', channel: start.payload.channel, message: { type: 'ack', id: 1 } }
  }
  receiver({ payload: packet })
  receiver({ payload: packet })
  assert.equal(messages.length, 1)
  receiver({ payload: { ...packet, from: 'log', seq: ++seq } })
  assert.equal(messages.length, 1)
  receiver({
    payload: {
      from: 'popup-host',
      to: 'overlay',
      seq: ++seq,
      payload: { kind: 'port-open', channel: 'reverse', toFrameId: 0, fromTabId: 55787, fromFrameId: 3000 }
    }
  })
  assert.equal(opened.length, 1)
  assert.equal(JSON.parse(opened[0].name).otherFrameId, 3000)
  assert.throws(() => hub.connectRemote({ frameId: 1000, name: '{}', owner }), /Unknown remote frame/)
  receiver({
    payload: {
      from: 'popup-host',
      to: 'overlay',
      seq: ++seq,
      payload: { kind: 'port-close', channel: start.payload.channel }
    }
  })
  assert.equal(disconnects.length, 1)
  assert.throws(() => port.postMessage({}), /Disconnected/)
  shutdown()
  assert.equal(hub.connectRemote, undefined)
  assert.equal(owner.ports.size, 0)
})

test('the surface makes Clutter pick again when its input region changed under a still pointer', () => {
  const { o, stage } = shellFixture()
  let relayouts = 0
  // As in Mutter: a window's actor, its surface container, then the surface actor that is picked,
  // the only one of them whose `has_pointer` is set.
  const node = (...children) => ({ has_pointer: false, get_children: () => children })
  const surfaceActor = node(),
    game = node(),
    chrome = node()
  const actor = {
    ...node(node(surfaceActor)),
    contains: (a) => a === surfaceActor,
    queue_relayout() {
      relayouts++
    }
  }
  const pointerOn = (a) => {
    for (const other of [surfaceActor, game, chrome]) other.has_pointer = other === a
  }
  // The pick is current: nothing to do, every 20 ms.
  pointerOn(game)
  stage.fresh = game
  o._repickSurface(actor, 20, 30, 0)
  assert.equal(relayouts, 0)
  // A pop-up opened: the surface now takes the whole screen, but Wayland input still goes to the game.
  stage.fresh = surfaceActor
  o._repickSurface(actor, 20, 30, 0)
  assert.equal(relayouts, 1)
  // It closed: the surface gave the screen back, but it would go on taking every click.
  pointerOn(surfaceActor)
  stage.fresh = game
  o._repickSurface(actor, 20, 30, 0)
  assert.equal(relayouts, 2)
  // A press keeps the window it started on, and other windows' picks are not the surface's business.
  o._repickSurface(actor, 20, 30, 1)
  assert.equal(relayouts, 2)
  pointerOn(game)
  stage.fresh = chrome
  o._repickSurface(actor, 20, 30, 0)
  assert.equal(relayouts, 2)
})
test('a click on the surface keeps its text up and hands the focus back to the window focused last', () => {
  const { o, context } = shellFixture()
  const rect = { x: 500, y: 100, width: 400, height: 300 }
  const game = {
    get_compositor_private: () => ({ get_paint_visibility: () => true, get_resource_scale: () => 1 }),
    get_pid: () => 99,
    get_stable_sequence: () => 7,
    get_buffer_rect: () => rect,
    showing_on_its_workspace: () => true,
    get_gtk_application_id: () => null,
    get_id: () => 9,
    get_title: () => 'Game',
    minimized: false
  }
  const surface = { get_pid: () => 8, get_title: () => 'Kimochi · overlay' }
  context.global.display = { focus_window: surface }
  o._tracked = { window: game, sequence: 7, sourceId: 'portal:window:1', pid: 99 }
  o._surface = { pid: 8, window: surface, previousFocus: null }
  assert.equal(o._trackedStatus().visible, true, 'focus on the surface itself does not hide it')
  let handler
  context.global.display.connect = (_name, f) => {
    handler = f
    return 1
  }
  context.Main.sessionMode.connect = () => 1
  context.global.stage.connect = () => 1
  const other = { get_pid: () => 8, get_title: () => 'Kimochi · popup-host' }
  // Only the notify::focus-window handler is exercised: install it alone.
  const install = o.enable
    .toString()
    .match(/this\._focusSignal = global\.display\.connect\('notify::focus-window', ([\s\S]*?\n {8}\}\));/)
  assert.ok(install, 'focus handler found')
  handler = vm.runInNewContext(`(function(){return ${install[1].slice(0, -1)}})`, context).call(o)
  let activated = null
  game.activate = () => {
    activated = game
  }
  context.global.display.focus_window = game
  handler()
  assert.equal(o._surface.previousFocus, game)
  context.global.display.focus_window = other
  handler()
  assert.equal(o._surface.previousFocus, game, 'never one of Kimochi’s own windows')
  context.global.get_current_time = () => 1
  context.global.display.focus_window = surface
  handler()
  assert.equal(activated, game)
})
test('the Yomitan API pop-up opens where Kimochi asks and stays above, once it maps', () => {
  const { o, context, actors } = shellFixture()
  let mapped = false,
    raised = 0
  const frame = { x: 0, y: 0, width: 520, height: 400 }
  const moves = []
  const popup = (pid, label) => ({
    get_pid: () => pid,
    get_title: () => `Kimochi · ${label}`,
    get_compositor_private: () => ({ get_paint_visibility: () => mapped }),
    is_override_redirect: () => false,
    is_above: () => raised > 0,
    make_above: () => raised++,
    get_frame_rect: () => frame,
    move_frame: (_user, x, y) => {
      moves.push([x, y])
      Object.assign(frame, { x, y })
    },
    activate: () => assert.fail('placing the pop-up must not activate it')
  })
  context.Gio = { DBus: { session: { call_sync: () => ({ deep_unpack: () => [8] }) } }, DBusCallFlags: { NONE: 0 } }
  context.GLib.VariantType = class {}
  context.global.display = { focus_window: null }
  const replies = []
  const inv = {
    get_sender: () => ':1.2',
    return_value: (v) => replies.push(JSON.parse(v.value[0])),
    return_dbus_error(_n, error) {
      this.error = error
    }
  }
  // Asked for before the window maps: remembered, and finished by the Shell's tick.
  o.OwnWindowAsync(
    [JSON.stringify({ label: 'reader-popup', rect: { x: 300.4, y: 260, width: 520, height: 400 } })],
    inv
  )
  assert.equal(inv.error, undefined)
  assert.deepEqual(replies.pop(), { pending: true })
  // Another process's window with the same title is never moved.
  actors.push({ meta_window: popup(99, 'reader-popup') })
  o._placeReaderPopups()
  assert.deepEqual(moves, [])
  actors.push({ meta_window: popup(8, 'reader-popup') })
  o._placeReaderPopups()
  assert.deepEqual(moves, [[300, 260]], 'moved before it shows, so it opens under the word')
  assert.equal(raised, 0, 'unmapped windows are not in Mutter’s stack')
  mapped = true
  for (let n = 0; n < 20; n++) o._placeReaderPopups()
  assert.equal(raised, 1, 'kept above other windows, raised once')
  assert.equal(moves.length, 1)
  // A nested level is its own window; a rect off every monitor is refused.
  o.OwnWindowAsync([JSON.stringify({ label: 'reader-popup-2', rect: { x: 40, y: 60, width: 520, height: 400 } })], inv)
  assert.equal(inv.error, undefined)
  o.OwnWindowAsync([JSON.stringify({ label: 'reader-popup', rect: { x: 5000, y: 60, width: 520, height: 400 } })], inv)
  assert.match(inv.error, /on a monitor/)
  o.OwnWindowAsync([JSON.stringify({ label: 'reader-popupx', rect: { x: 40, y: 60, width: 520, height: 400 } })], inv)
  assert.match(inv.error, /Unsupported own window/)
})
test('a Yomitan API pop-up that Mutter activates as it maps hands the focus back, unless clicked', () => {
  const { o, context } = shellFixture()
  const idle = []
  context.GLib.idle_add = (_priority, fn) => idle.push(fn)
  context.GLib.PRIORITY_DEFAULT_IDLE = 0
  context.global.get_current_time = () => 1
  let activated = 0
  const log = { get_title: () => 'Kimochi · log', get_pid: () => 8, get_compositor_private: () => ({}) }
  log.activate = () => {
    activated++
    context.global.display.focus_window = log
  }
  const popup = {
    get_title: () => 'Kimochi · reader-popup',
    get_pid: () => 8,
    get_frame_rect: () => ({ x: 100, y: 100, width: 400, height: 300 })
  }
  context.global.display = { focus_window: log }
  context.Gio = { DBus: { session: { call_sync: () => ({ deep_unpack: () => [8] }) } }, DBusCallFlags: { NONE: 0 } }
  context.GLib.VariantType = class {}
  const inv = { get_sender: () => ':1.2', return_value() {}, return_dbus_error() {} }
  o.OwnWindowAsync([JSON.stringify({ label: 'reader-popup', rect: { x: 100, y: 100, width: 400, height: 300 } })], inv)
  assert.equal(o._readerPopupTookFocus(log), false, 'other windows are not its business')
  context.global.display.focus_window = popup
  assert.equal(o._readerPopupTookFocus(popup), true)
  for (const fn of idle.splice(0)) fn()
  assert.equal(activated, 1, 'the Log has the keyboard again')
  // A click on the card keeps the focus there (scrolling, Add to Anki).
  context.global.get_pointer = () => [150, 150, 1]
  context.global.display.focus_window = popup
  assert.equal(o._readerPopupTookFocus(popup), true)
  for (const fn of idle.splice(0)) fn()
  assert.equal(activated, 1)
})

test('a new reading from the same client keeps its surface and pop-up up; another source closes them', () => {
  const { o, context } = shellFixture()
  const signals = []
  o._bus = { emit_signal: (name) => signals.push({ name }) }
  context.Main.panel = { get_paint_visibility: () => false, height: 32 }
  context.Main.layoutManager.primaryMonitor = context.Main.layoutManager.monitors[0]
  context.Gio = {
    DBus: { session: {} },
    BusNameWatcherFlags: { NONE: 0 },
    bus_watch_name_on_connection: () => 1,
    bus_unwatch_name() {}
  }
  context.St = {
    Widget: class {
      set_position() {}
      set_size() {}
    }
  }
  o._group = { add_child() {}, destroy_all_children() {}, visible: false }
  o._hideButton = { visible: false, hide() {} }
  let hidden = 0
  const window = { get_compositor_private: () => ({ hide: () => hidden++ }) }
  const inv = {
    get_sender: () => ':1.2',
    return_value() {},
    return_dbus_error(_n, message) {
      throw new Error(message)
    }
  }
  const present = (sourceId, frameId) =>
    o.PresentAsync(
      [
        JSON.stringify({
          sourceKind: 'screen',
          sourceId,
          frameId,
          words: [{ x: 10, y: 50, width: 20, height: 20, text: '試' }]
        })
      ],
      inv
    )
  present('portal:display:1', 1)
  o._surface = { owner: ':1.2', sourceKind: 'screen', sourceId: 'portal:display:1', window }
  o._popupSourceKind = 'desktop'
  // A blinking text cursor: the words change with each reading.
  present('portal:display:1', 2)
  present('portal:display:1', 3)
  assert.ok(o._surface, 'the surface stays')
  assert.equal(hidden, 0, 'the overlay window is never hidden')
  assert.equal(signals.filter((s) => s.name === 'Dismiss').length, 0, 'the pop-up stays')
  present('portal:display:2', 4)
  assert.equal(o._surface, null)
  assert.equal(hidden, 1)
})

test('the surface stays up with no words while the client has its own content (the Text Hooker card)', () => {
  const { o } = shellFixture()
  o._words = []
  o._surface = { sourceKind: 'screen', sourceId: 'portal:display:1', rect: { x: 0, y: 0, width: 1000, height: 800 } }
  assert.equal(o._surfaceState().visible, false)
  o._surface.content = true
  assert.equal(o._surfaceState().visible, true)
})

test('"Hide Kimochi" stays up for a surface showing only the card: the surface is shown only with it', () => {
  const { o } = shellFixture()
  o._hideButton = { visible: false }
  o._words = []
  o._syncHideButton()
  assert.equal(o._hideButton.visible, false)
  o._surface = { content: true }
  o._syncHideButton()
  assert.equal(o._hideButton.visible, true, 'no words, but the card')
  o._finishSurface()
  assert.equal(o._hideButton.visible, false)
  o._words = [{}]
  o._syncHideButton()
  assert.equal(o._hideButton.visible, true)
  // Every place that set it from the words alone goes through the one rule.
  assert.doesNotMatch(source, /_hideButton\.visible = (this\._)?words\.length > 0;/)
})

test("a press anywhere outside the surface's own pop-up closes it in one click; on it, or with Shift, it stays", () => {
  const { o } = shellFixture()
  const signals = []
  o._bus = { emit_signal: (name) => signals.push(name) }
  o._surface = { owner: ':1.2' }
  o._buttonTimer = 1 // no GLib timers here: presses are fed to `_outsidePress` directly
  const inv = {
    get_sender: () => ':1.2',
    return_value() {},
    return_dbus_error(_n, message) {
      throw new Error(message)
    }
  }
  o.SurfaceAsync([JSON.stringify({ operation: 'popup', rects: [{ x: 100, y: 100, width: 300, height: 200 }] })], inv)
  o._outsidePress(150, 150, 0)
  assert.deepEqual(signals, [], 'a press on the pop-up keeps it')
  o._outsidePress(600, 600, 2)
  assert.deepEqual(signals, [], 'a press with Shift is a lookup, not a click away')
  o._outsidePress(600, 600, 0)
  assert.deepEqual(signals, ['Dismiss'])
  assert.equal(o._surfacePopup, null)
  o._outsidePress(600, 600, 0)
  assert.deepEqual(signals, ['Dismiss'], 'once')
  assert.throws(
    () =>
      o.SurfaceAsync([JSON.stringify({ operation: 'popup', rects: [] })], {
        ...inv,
        get_sender: () => ':1.9'
      }),
    /Another client/
  )
})

test("a window linked by its own id keeps Kimochi's pid, so Kimochi in front keeps the text up", async () => {
  const source = await readFile(new URL('../src-tauri/gnome-extension/implementation.js', import.meta.url), 'utf8')
  assert.match(source, /this\._bindTracked\(win, sender, data\.sourceId, false, 'native', callerPid\(sender\)\)/)
  assert.doesNotMatch(source, /'native', win\.get_pid\(\)/)
})

test('with OCR not running, the Text Hooker card keeps its surface on the window the Shell tracks', async () => {
  const savedWindow = globalThis.window,
    savedInterval = globalThis.setInterval
  const calls = []
  const bounds = { x: 50, y: 60, width: 500, height: 400 }
  // OCR other text and Auto align off: nothing is read, and the last reading was cleared.
  const state = { geometry: false, info: null, annotations: [], appliedScanId: null, scanning: false }
  const status = {
    available: true,
    sharedOverlay: true,
    monitors: [{ x: 0, y: 0, width: 1000, height: 800 }],
    tracked: { sourceId: 'x11:window:7', bounds, visible: true }
  }
  globalThis.window = {
    __KIMOCHI_PLATFORM__: { os: 'linux' },
    __TAURI__: {
      core: {
        invoke: async (_cmd, { operation, payload }) => {
          calls.push({ operation, payload })
          if (operation === 'status') return status
          if (operation === 'surface') return { rect: bounds, visible: true }
          return {}
        }
      }
    }
  }
  globalThis.setInterval = () => 0
  try {
    let own = 'x11:window:7'
    const bridge = await installGnomeOverlay(
      {},
      state,
      () => true,
      () => {},
      { renderer: { clear() {}, render() {} }, setting: () => undefined, ownContent: () => own }
    )
    await bridge.update()
    assert.equal(bridge.shared, true)
    const present = calls.findLast((c) => c.operation === 'present').payload
    assert.equal(present.sourceId, 'x11:window:7')
    assert.deepEqual(present.referenceBounds, bounds)
    assert.equal(present.words.length, 0)
    assert.equal(calls.findLast((c) => c.operation === 'surface').payload.content, true)
    assert.deepEqual(state.origin, bounds, 'the card is placed in the surface')
    own = 'x11:window:8'
    await bridge.update()
    assert.equal(bridge.shared, false, 'not over a window the Shell is not tracking')
  } finally {
    globalThis.window = savedWindow
    globalThis.setInterval = savedInterval
  }
})

test("on GNOME a redraw shows a change to the card at once, not with the game's next line", async () => {
  const overlay = await readFile(new URL('../ui/overlay.js', import.meta.url), 'utf8')
  const draw = overlay.slice(
    overlay.indexOf('\nfunction drawText() {'),
    overlay.indexOf('\n}\n', overlay.indexOf('\nfunction drawText() {'))
  )
  const gnome = draw.slice(
    draw.indexOf('if (waylandDisabled) {'),
    draw.indexOf('return', draw.indexOf('if (waylandDisabled) {'))
  )
  assert.match(gnome, /syncHookCard\(\)/)
})
