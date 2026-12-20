/**
 * The pictures and videos of each release's What's new (site-docs/public/whats-new/<slug>/), drawn
 * from the browser preview harness by `npm run whats-new:media` (scripts/whats-new-media.mjs).
 *
 * A shot is a docs shot (site-docs/shots/shots.config.mjs explains page, size, crop, actions, marks)
 * on a 16:9 banner: the window centred on a branded backdrop, exported at 1920×1080.
 *
 *   id       the file name: <id>.webp, and <id>.webm / <id>.mp4 with `video`
 *   canvas   the banner's size in CSS pixels, 16:9 (default [1280, 720]); smaller zooms in, since
 *            every banner is drawn at 1920 pixels wide
 *   offset   [dx, dy] moves the window off centre (room for notes on one side)
 *   theme    'dark' (default) or 'light'
 *   video    a muted loop (<id>.webm, <id>.mp4), rendered a frame at a time (scripts/whats-new-media.mjs):
 *              film       the steps, in order; each moves, then marks, then holds `after` ms:
 *                           { cursor: target, ms }      glide the pointer to a target
 *                           { click: target, ms }       glide there and press, for real
 *                           { camera: { target, zoom, fx, fy } | 'wide', ms }   zoom and pan
 *                           { note: mark }, { glow: target, radius }, { clear: true }, { hide: true }
 *              from       where the pointer starts ({ x, y, hidden })
 *              act        run the shot's own actions first (the film starts from the still's state)
 *              poster     write the still from the film, this many ms in, so the two match
 *              lead, crossfade   ms held before the first step, and blended back into the first frame
 *   html     instead of `page`, a page of its own (for pictures that are not the app)
 */

const MAIN = [900, 560]

const BOX = (fill) =>
  `<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="${fill}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 8 12 3 3 8v8l9 5 9-5z"/><path d="m3 8 9 5 9-5M12 13v8"/></svg>`

const LINUX_PACKAGES = `<!doctype html><meta charset="utf-8"><style>
  @import '/node_modules/@fontsource-variable/figtree/wght.css';
  :root { color-scheme: dark; font-family: 'Figtree Variable', system-ui, sans-serif; }
  body { margin: 0; height: 100vh; display: grid; place-items: center; background: #111113; color: #edeef0; }
  .wrap { width: 640px; }
  h1 { margin: 0 0 6px; font-size: 22px; font-weight: 620; letter-spacing: -0.01em; }
  p.sub { margin: 0 0 22px; color: #b0b4ba; font-size: 14px; }
  .pkg { display: flex; align-items: center; gap: 16px; padding: 14px 16px; border-radius: 12px; background: #18191b; box-shadow: inset 0 0 0 1px #d3edf81d; margin-bottom: 10px; }
  .pkg.lead { background: linear-gradient(180deg, #1d2136, #18191b); box-shadow: inset 0 0 0 1px #5472e4aa, 0 10px 30px -12px #3e63dd88; }
  .icon { width: 44px; height: 44px; border-radius: 10px; display: grid; place-items: center; font-weight: 700; font-size: 13px; }
  .flatpak { background: #4a86cf; color: #fff; }
  .appimage { background: #2b2d31; color: #b0b4ba; }
  .deb { background: #2b2d31; color: #b0b4ba; }
  .name { font-size: 15px; font-weight: 560; }
  .meta { color: #80838d; font-size: 12.5px; margin-top: 2px; }
  .badge { margin-left: auto; font-size: 11.5px; font-weight: 600; color: #9eb1ff; background: #3e63dd2e; padding: 3px 8px; border-radius: 999px; }
  pre { margin: 18px 0 0; padding: 12px 14px; border-radius: 10px; background: #0b0b0d; box-shadow: inset 0 0 0 1px #d3edf81d; color: #c5cad3; font: 13px/1.5 ui-monospace, 'SF Mono', Menlo, monospace; }
  pre b { color: #7ee0a3; font-weight: 500; }
</style>
<div class="wrap">
  <h1>Kimochi 1.4 for Linux</h1>
  <p class="sub">Pick the package that suits your desktop. Each one updates itself.</p>
  <div class="pkg lead"><div class="icon flatpak">${BOX('#fff')}</div><div><div class="name">Kimochi_1.4.0_x86_64.flatpak</div><div class="meta">Flatpak · GNOME, KDE Plasma, Hyprland · x86_64 and aarch64</div></div><span class="badge">New</span></div>
  <div class="pkg"><div class="icon appimage">${BOX('#b0b4ba')}</div><div><div class="name">Kimochi_1.4.0_amd64.AppImage</div><div class="meta">AppImage · runs anywhere, Steam Deck too</div></div></div>
  <div class="pkg"><div class="icon deb">${BOX('#b0b4ba')}</div><div><div class="name">Kimochi_1.4.0_amd64.deb</div><div class="meta">Debian and Ubuntu</div></div></div>
  <pre><b>$</b> flatpak install --user Kimochi_1.4.0_x86_64.flatpak</pre>
</div>`

/**
 * Hooked text and OCR together, as line art: a game screen in thin outlines, the hooked dialogue
 * in a solid accent box, the name plate and the choices in dashed OCR boxes. The page itself is
 * transparent, so the drawing sits straight on the banner.
 */
const HOOK_AND_OCR = `<!doctype html><meta charset="utf-8"><style>
  @import '/node_modules/@fontsource-variable/figtree/wght.css';
  :root { color-scheme: dark; font-family: 'Figtree Variable', system-ui, sans-serif; }
  html, body { margin: 0; background: transparent; }
  body { width: 660px; height: 400px; position: relative; }
  .screen { position: absolute; inset: 20px; border-radius: 18px; }
  svg.art { position: absolute; inset: 0; width: 100%; height: 100%; overflow: visible; }
  .art .line { stroke: rgb(205 212 240 / 0.42); }
  .art .soft { stroke: rgb(205 212 240 / 0.2); }
  .box { position: absolute; border-radius: 10px; color: #e8ebf7; }
  .dialogue { left: 36px; right: 36px; bottom: 28px; height: 92px; padding: 16px 22px; box-sizing: border-box;
    border: 1.5px solid #6f8cff; background: rgb(20 24 44 / 0.86); box-shadow: 0 0 0 5px rgb(111 140 255 / 0.14), 0 0 28px 2px rgb(111 140 255 / 0.25);
    font: 500 21px/1.6 'Hiragino Sans', 'Noto Sans JP', sans-serif; letter-spacing: 0.02em; }
  .nameplate { left: 50px; bottom: 132px; padding: 5px 14px; border: 1.5px dashed #5fd4b4; background: rgb(18 26 34 / 0.8);
    font: 600 16px/1.4 'Hiragino Sans', 'Noto Sans JP', sans-serif; color: #c9f3e7; }
  .choices { right: 52px; top: 48px; width: 182px; padding: 8px; box-sizing: border-box; border: 1.5px dashed #5fd4b4; background: rgb(18 26 34 / 0.72); }
  .choice { padding: 7px 12px; border-radius: 6px; font: 500 15px/1.3 'Hiragino Sans', 'Noto Sans JP', sans-serif; color: #d7f5ec; border: 1px solid rgb(95 212 180 / 0.28); }
  .choice + .choice { margin-top: 6px; }
  .tag { position: absolute; top: -11px; left: 12px; padding: 1px 8px; border-radius: 999px; font: 650 10.5px/1.6 'Figtree Variable', sans-serif; letter-spacing: 0.06em; text-transform: uppercase; }
  .tag.hook { background: #6f8cff; color: #0d1022; }
  .tag.ocr { background: #5fd4b4; color: #0b1a16; }
</style>
<div class="screen">
  <svg class="art" viewBox="0 0 620 360" fill="none" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
    <rect class="line" x="0.7" y="0.7" width="618.6" height="358.6" rx="18" />
    <circle class="line" cx="96" cy="70" r="22" />
    <path class="soft" d="M60 70h-14M146 70h-14M96 34v-12M96 118v-12" />
    <path class="line" d="M0 214 C 70 180, 120 176, 176 196 S 290 240, 360 214 S 520 168, 620 196" />
    <path class="soft" d="M0 240 C 110 222, 200 236, 300 250 S 500 238, 620 230" />
    <path class="line" d="M232 214v-58l22-24 22 24v58M244 186h20M250 156h8" />
    <circle class="line" cx="430" cy="126" r="30" />
    <path class="line" d="M372 238c6-46 28-70 58-70s52 24 58 70" />
    <path class="soft" d="M412 122c4 4 10 4 14 0M434 122c4 4 10 4 14 0M420 140c6 4 14 4 20 0" />
  </svg>
  <div class="box choices"><span class="tag ocr">OCR</span><div class="choice">本当のことを話す</div><div class="choice">黙っておく</div></div>
  <div class="box nameplate"><span class="tag ocr">OCR</span>紅莉栖</div>
  <div class="box dialogue"><span class="tag hook">Hook</span>「ねえ、さっきの話……本当なの？」</div>
</div>`

/**
 * Agent scripts: two windows side by side, each a live harness page in its own frame (targets
 * reach into them with `in`). Left, the sidebar hooking with a game's Agent script; right,
 * Settings → Text Hooker with Custom scripts on.
 */
const AGENT_SCRIPTS = `<!doctype html><meta charset="utf-8"><style>
  :root { color-scheme: dark; }
  html, body { margin: 0; background: transparent; }
  body { width: 1100px; height: 560px; display: flex; gap: 36px; align-items: center; justify-content: center; }
  .win { overflow: hidden; border-radius: 12px; background: #111113; box-shadow: 0 0 0 1px rgb(255 255 255 / 0.09), 0 24px 60px -20px rgb(0 0 0 / 0.7); }
  .win iframe { border: 0; display: block; }
  .left { width: 450px; height: 330px; }
  .left iframe { width: 900px; height: 760px; margin: -292px 0 0 -8px; }
  .right { width: 540px; height: 330px; }
  .right iframe { width: 920px; height: 700px; margin: -100px 0 0 -370px; }
</style>
<div class="win left"><iframe id="sidebar" src="/dev/panel.html?window=log&input=hook&platform=windows&agent=hooked&theme=dark&ext=ready"></iframe></div>
<div class="win right"><iframe id="settings" src="/dev/panel.html?window=settings&tab=texthooker&platform=windows&theme=dark&ext=ready"></iframe></div>`

// The Agent scripts film: how far it zooms on each window, and what it rings.
const ZOOM = 1.5
const HOOK_ITEM = { in: '#sidebar', selector: '.src-hook-menu [role="menuitem"]', index: 0, pad: 0 }
const HOOK_NOTE = 200
const SCRIPTS = { in: '#settings', selector: '.th-custom-scripts', pad: 2 }

/**
 * Game-only sentence audio, in abstract line art (matching HOOK_AND_OCR): three minimal source
 * nodes on the left — only the game's waveform flows through into the Anki audio card on the
 * right, while music and voice chat fade out at the boundary. Quiet OS marks sit underneath.
 */
const GAME_AUDIO = `<!doctype html><meta charset="utf-8"><style>
  :root { color-scheme: dark; }
  html, body { margin: 0; background: transparent; }
  body { width: 760px; height: 420px; display: grid; place-items: center; }
  svg { width: 760px; height: 420px; overflow: visible; }
</style>
<svg viewBox="0 0 760 420" fill="none" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <linearGradient id="wave-grad" x1="205" y1="186" x2="540" y2="186" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#6f8cff"/>
      <stop offset="55%" stop-color="#8ba6ff"/>
      <stop offset="100%" stop-color="#5fd4b4"/>
    </linearGradient>
    <filter id="glow-indigo" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="8" result="b"/>
      <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
    <filter id="glow-soft" x="-25%" y="-25%" width="150%" height="150%">
      <feGaussianBlur stdDeviation="5" result="b"/>
      <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
  </defs>

  <!-- Subtle vertical filter boundary -->
  <line x1="336" y1="54" x2="336" y2="318" stroke="rgb(205 212 240 / 0.16)" stroke-width="1.2" stroke-dasharray="4 6"/>

  <!-- TOP SOURCE: Music (dimmed, stopped at boundary) -->
  <g opacity="0.34">
    <rect x="74" y="64" width="128" height="72" rx="14" stroke="rgb(205 212 240 / 0.7)" stroke-width="1.35" fill="rgb(20 22 36 / 0.35)"/>
    <g transform="translate(124, 86)" stroke="rgb(205 212 240 / 0.9)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <path d="M9 19V5l12-2.2V17"/>
      <circle cx="6" cy="19" r="3"/>
      <circle cx="18" cy="17" r="3"/>
    </g>
    <!-- Muted wave stopping before the filter line -->
    <path d="M202 100 C220 92, 234 108, 252 100 C268 93, 282 106, 298 100" stroke="rgb(205 212 240 / 0.55)" stroke-width="1.4" stroke-dasharray="3 4" stroke-linecap="round"/>
    <!-- Small X stop mark -->
    <g transform="translate(336, 100)" stroke="rgb(205 212 240 / 0.7)" stroke-width="1.4" stroke-linecap="round">
      <circle cx="0" cy="0" r="9" fill="#131522" stroke="rgb(205 212 240 / 0.35)" stroke-width="1.2"/>
      <path d="M-3 -3 L3 3 M3 -3 L-3 3"/>
    </g>
  </g>

  <!-- BOTTOM SOURCE: Voice chat / calls (dimmed, stopped at boundary) -->
  <g opacity="0.34">
    <rect x="74" y="236" width="128" height="72" rx="14" stroke="rgb(205 212 240 / 0.7)" stroke-width="1.35" fill="rgb(20 22 36 / 0.35)"/>
    <g transform="translate(126, 258)" stroke="rgb(205 212 240 / 0.9)" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <rect x="8" y="2" width="8" height="12" rx="4"/>
      <path d="M4 11a8 8 0 0 0 16 0M12 19v4M8.5 23h7"/>
    </g>
    <!-- Muted wave stopping before the filter line -->
    <path d="M202 272 C222 279, 238 265, 256 272 C272 278, 286 267, 298 272" stroke="rgb(205 212 240 / 0.55)" stroke-width="1.4" stroke-dasharray="3 4" stroke-linecap="round"/>
    <!-- Small X stop mark -->
    <g transform="translate(336, 272)" stroke="rgb(205 212 240 / 0.7)" stroke-width="1.4" stroke-linecap="round">
      <circle cx="0" cy="0" r="9" fill="#131522" stroke="rgb(205 212 240 / 0.35)" stroke-width="1.2"/>
      <path d="M-3 -3 L3 3 M3 -3 L-3 3"/>
    </g>
  </g>

  <!-- MIDDLE SOURCE (HERO): Selected Game Window -->
  <g>
    <rect x="64" y="142" width="148" height="88" rx="16" fill="rgb(20 24 44 / 0.88)" stroke="#6f8cff" stroke-width="1.6" filter="url(#glow-indigo)"/>
    <!-- Subtle inner window header bar -->
    <line x1="65" y1="162" x2="211" y2="162" stroke="rgb(111 140 255 / 0.25)" stroke-width="1"/>
    <circle cx="79" cy="152" r="2.2" fill="rgb(111 140 255 / 0.55)"/>
    <circle cx="88" cy="152" r="2.2" fill="rgb(111 140 255 / 0.35)"/>
    <!-- Gamepad outline inside window -->
    <g transform="translate(120, 174)" stroke="#dfe6ff" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
      <rect x="2" y="7" width="32" height="20" rx="7"/>
      <path d="M10 17h6M13 14v6"/>
      <circle cx="24" cy="15" r="1.2" fill="#dfe6ff" stroke="none"/>
      <circle cx="27.5" cy="18.5" r="1.2" fill="#dfe6ff" stroke="none"/>
    </g>
  </g>

  <!-- LUMINOUS AUDIO STREAM flowing straight through the boundary to the card -->
  <g>
    <!-- Soft outer glow path -->
    <path d="M212 186 L252 186 L264 166 L276 206 L290 156 L304 214 L318 164 L336 186 L362 186 L376 154 L390 218 L404 146 L418 222 L432 162 L446 204 L458 176 L470 186 L536 186"
      stroke="url(#wave-grad)" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round" opacity="0.22" filter="url(#glow-soft)"/>
    <!-- Crisp waveform line -->
    <path d="M212 186 L252 186 L264 166 L276 206 L290 156 L304 214 L318 164 L336 186 L362 186 L376 154 L390 218 L404 146 L418 222 L432 162 L446 204 L458 176 L470 186 L536 186"
      stroke="url(#wave-grad)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
    <!-- Boundary pass-through dot -->
    <circle cx="336" cy="186" r="5" fill="#131626" stroke="#8ba6ff" stroke-width="1.8"/>
    <circle cx="336" cy="186" r="2" fill="#dfe6ff"/>
  </g>

  <!-- RIGHT TARGET: Minimal Anki Card outline receiving the clean audio -->
  <g>
    <rect x="536" y="108" width="154" height="156" rx="16" fill="rgb(18 24 34 / 0.84)" stroke="#5fd4b4" stroke-width="1.5" filter="url(#glow-soft)"/>
    <!-- Abstract image region on card -->
    <rect x="554" y="126" width="118" height="62" rx="8" stroke="rgb(95 212 180 / 0.35)" stroke-width="1.2" stroke-dasharray="3 3"/>
    <path d="M562 178 C584 162, 606 160, 628 169 S656 174, 666 168" stroke="rgb(95 212 180 / 0.35)" stroke-width="1.2" stroke-linecap="round"/>
    <circle cx="580" cy="144" r="6" stroke="rgb(95 212 180 / 0.38)" stroke-width="1.2"/>
    <!-- Abstract sentence lines -->
    <line x1="554" y1="206" x2="648" y2="206" stroke="rgb(205 212 240 / 0.42)" stroke-width="2" stroke-linecap="round"/>
    <line x1="554" y1="219" x2="616" y2="219" stroke="rgb(205 212 240 / 0.24)" stroke-width="2" stroke-linecap="round"/>
    <!-- Audio pill inside card -->
    <rect x="554" y="233" width="118" height="20" rx="10" fill="rgb(95 212 180 / 0.14)" stroke="rgb(95 212 180 / 0.55)" stroke-width="1.2"/>
    <polygon points="565,239 565,247 572,243" fill="#5fd4b4"/>
    <g stroke="#5fd4b4" stroke-width="1.5" stroke-linecap="round">
      <line x1="582" y1="241" x2="582" y2="245"/>
      <line x1="588" y1="238" x2="588" y2="248"/>
      <line x1="594" y1="240" x2="594" y2="246"/>
      <line x1="600" y1="237" x2="600" y2="249"/>
      <line x1="606" y1="239" x2="606" y2="247"/>
      <line x1="612" y1="241" x2="612" y2="245"/>
      <line x1="618" y1="238" x2="618" y2="248"/>
      <line x1="624" y1="240" x2="624" y2="246"/>
      <line x1="630" y1="241" x2="630" y2="245"/>
    </g>
    <!-- Subtle sparkle at top-right corner -->
    <path d="M686 92 L688.5 98.5 L695 101 L688.5 103.5 L686 110 L683.5 103.5 L677 101 L683.5 98.5 Z" fill="#5fd4b4" opacity="0.85"/>
  </g>

  <!-- QUIET OS MARKS: Windows · Linux · Mac (monochrome outlines, no box chrome) -->
  <g transform="translate(310, 354)" opacity="0.52">
    <!-- Windows -->
    <g transform="translate(0, 0)" fill="rgb(205 212 240)">
      <rect x="2" y="2" width="7.2" height="7.2" rx="1"/>
      <rect x="10.8" y="2" width="7.2" height="7.2" rx="1"/>
      <rect x="2" y="10.8" width="7.2" height="7.2" rx="1"/>
      <rect x="10.8" y="10.8" width="7.2" height="7.2" rx="1"/>
    </g>
    <circle cx="40" cy="10" r="1.5" fill="rgb(205 212 240 / 0.55)"/>
    <!-- Linux terminal mark -->
    <g transform="translate(60, 0)" stroke="rgb(205 212 240)" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">
      <rect x="1" y="2.5" width="18" height="15" rx="2.5"/>
      <path d="M5.5 8l3 2.2-3 2.2M10.5 12.6h4"/>
    </g>
    <circle cx="100" cy="10" r="1.5" fill="rgb(205 212 240 / 0.55)"/>
    <!-- Apple mark -->
    <g transform="translate(120, -1)" fill="rgb(205 212 240)">
      <path d="M14.4 11.7c0-1.8 1.4-2.7 1.5-2.8-.9-1.3-2.2-1.4-2.6-1.4-1.1-.1-2.2.6-2.7.6-.5 0-1.4-.6-2.3-.6-1.2 0-2.3.7-3 1.8-1.3 2.2-.4 5.4.9 7.2.6.9 1.3 1.9 2.2 1.8.9-.04 1.3-.5 2.3-.5s1.4.5 2.3.5c1 0 1.6-.9 2.2-1.8.7-1 1-2 1-2.1 0 0-1.8-.7-1.8-2.7z"/>
      <path d="M12.7 6c.4-.6.8-1.4.7-2.2-.7 0-1.6.4-2.1 1.1-.4.5-.8 1.3-.7 2.1.8.1 1.6-.4 2.1-1z"/>
    </g>
  </g>
</svg>`

/**
 * Linux & Flatpak in abstract line art (matching HOOK_AND_OCR): a luminous isometric Flatpak
 * cube at the centre, connected by delicate dashed arcs to four minimal line-art medallions
 * representing Linux desktops, text hooking, audio/voice, and capture/overlay. No text walls.
 */
const LINUX_1_5 = `<!doctype html><meta charset="utf-8"><style>
  :root { color-scheme: dark; }
  html, body { margin: 0; background: transparent; }
  body { width: 760px; height: 420px; display: grid; place-items: center; }
  svg { width: 760px; height: 420px; overflow: visible; }
</style>
<svg viewBox="0 0 760 420" fill="none" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <radialGradient id="cube-aura" cx="50%" cy="50%" r="50%">
      <stop offset="0%" stop-color="#6f8cff" stop-opacity="0.28"/>
      <stop offset="60%" stop-color="#6f8cff" stop-opacity="0.06"/>
      <stop offset="100%" stop-color="#6f8cff" stop-opacity="0"/>
    </radialGradient>
    <linearGradient id="cube-top" x1="380" y1="118" x2="380" y2="210" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#8ba6ff" stop-opacity="0.34"/>
      <stop offset="100%" stop-color="#3e63dd" stop-opacity="0.14"/>
    </linearGradient>
    <linearGradient id="cube-left" x1="300" y1="164" x2="380" y2="302" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#3e63dd" stop-opacity="0.32"/>
      <stop offset="100%" stop-color="#192040" stop-opacity="0.72"/>
    </linearGradient>
    <linearGradient id="cube-right" x1="460" y1="164" x2="380" y2="302" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#5fd4b4" stop-opacity="0.22"/>
      <stop offset="100%" stop-color="#141a32" stop-opacity="0.72"/>
    </linearGradient>
    <filter id="glow-cube" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur stdDeviation="8" result="b"/>
      <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
  </defs>

  <!-- Ambient radial glow behind centerpiece -->
  <circle cx="380" cy="210" r="168" fill="url(#cube-aura)"/>

  <!-- Concentric geometric rings -->
  <circle cx="380" cy="210" r="126" stroke="rgb(205 212 240 / 0.16)" stroke-width="1.2" stroke-dasharray="4 6"/>
  <circle cx="380" cy="210" r="172" stroke="rgb(205 212 240 / 0.08)" stroke-width="1"/>

  <!-- Subtle connector paths from the four orbiting nodes to the hub -->
  <g stroke="rgb(205 212 240 / 0.28)" stroke-width="1.3" stroke-dasharray="3 5" stroke-linecap="round">
    <path d="M204 128 C252 128, 272 156, 306 174"/>
    <path d="M556 128 C508 128, 488 156, 454 174"/>
    <path d="M204 292 C252 292, 272 264, 306 246"/>
    <path d="M556 292 C508 292, 488 264, 454 246"/>
  </g>
  <!-- Connector anchor dots -->
  <circle cx="306" cy="174" r="3" fill="#6f8cff"/>
  <circle cx="454" cy="174" r="3" fill="#5fd4b4"/>
  <circle cx="306" cy="246" r="3" fill="#5fd4b4"/>
  <circle cx="454" cy="246" r="3" fill="#6f8cff"/>

  <!-- CENTERPIECE: Luminous Isometric Flatpak Cube -->
  <g filter="url(#glow-cube)">
    <!-- Top face -->
    <polygon points="380,124 454,167 380,210 306,167" fill="url(#cube-top)" stroke="#8ba6ff" stroke-width="1.7" stroke-linejoin="round"/>
    <!-- Left face -->
    <polygon points="306,167 380,210 380,296 306,253" fill="url(#cube-left)" stroke="#6f8cff" stroke-width="1.7" stroke-linejoin="round"/>
    <!-- Right face -->
    <polygon points="454,167 380,210 380,296 454,253" fill="url(#cube-right)" stroke="#5fd4b4" stroke-width="1.7" stroke-linejoin="round"/>
    <!-- Inner package seam (the iconic Flatpak ribbon / inner cube detail) -->
    <path d="M343 145.5 L417 188.5 L417 231" stroke="rgb(223 230 255 / 0.55)" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" stroke-dasharray="3 4"/>
    <!-- Bright centre vertex dot -->
    <circle cx="380" cy="210" r="4" fill="#dfe6ff"/>
  </g>

  <!-- NODE 1 (Top-left): Linux Desktops / Wayland & Tiling windows -->
  <g transform="translate(128, 92)">
    <rect width="76" height="72" rx="16" fill="rgb(20 24 44 / 0.82)" stroke="rgb(111 140 255 / 0.6)" stroke-width="1.4"/>
    <g transform="translate(21, 20)" stroke="#cfd8ff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <rect x="1" y="2" width="32" height="28" rx="4"/>
      <line x1="1" y1="9" x2="33" y2="9" stroke="rgb(111 140 255 / 0.55)"/>
      <path d="M8 16l4 3-4 3M16 22h7"/>
    </g>
  </g>

  <!-- NODE 2 (Top-right): Text Hooking -->
  <g transform="translate(556, 92)">
    <rect width="76" height="72" rx="16" fill="rgb(18 26 36 / 0.82)" stroke="rgb(95 212 180 / 0.6)" stroke-width="1.4"/>
    <g transform="translate(22, 19)" stroke="#c9f3e7" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round">
      <circle cx="16" cy="5.5" r="3"/>
      <path d="M16 8.5v13a6.5 6.5 0 0 1-13 0v-2.5l3 2.5"/>
      <path d="M22 14h8M22 19.5h6" stroke="#5fd4b4" stroke-width="1.5"/>
    </g>
  </g>

  <!-- NODE 3 (Bottom-left): Audio & Pronunciations -->
  <g transform="translate(128, 256)">
    <rect width="76" height="72" rx="16" fill="rgb(18 26 36 / 0.82)" stroke="rgb(95 212 180 / 0.6)" stroke-width="1.4"/>
    <g transform="translate(21, 20)" stroke="#c9f3e7" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round">
      <path d="M3 12v8h6l8 6V6l-8 6H3Z"/>
      <path d="M22 11a6.5 6.5 0 0 1 0 10" stroke="#5fd4b4"/>
      <path d="M26 7.5a11 11 0 0 1 0 17" stroke="#5fd4b4" opacity="0.65"/>
    </g>
  </g>

  <!-- NODE 4 (Bottom-right): Direct Capture & Smooth Overlays -->
  <g transform="translate(556, 256)">
    <rect width="76" height="72" rx="16" fill="rgb(20 24 44 / 0.82)" stroke="rgb(111 140 255 / 0.6)" stroke-width="1.4"/>
    <g transform="translate(21, 20)" stroke="#cfd8ff" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <path d="M3 10V5a2 2 0 0 1 2-2h5M24 3h5a2 2 0 0 1 2 2v5M31 22v5a2 2 0 0 1-2 2h-5M10 29H5a2 2 0 0 1-2-2v-5"/>
      <rect x="9" y="10" width="16" height="12" rx="2.5" stroke="#6f8cff" fill="rgb(111 140 255 / 0.14)"/>
    </g>
  </g>

  <!-- Quiet decorative corner stars/ticks echoing the site's visual polish -->
  <g stroke="rgb(205 212 240 / 0.3)" stroke-width="1.2" stroke-linecap="round">
    <path d="M380 56v10M375 61h10"/>
    <path d="M380 354v10M375 359h10"/>
  </g>
</svg>`

export const RELEASES = {
  next: [
    {
      id: 'anki-cards',
      page: 'panel.html?window=settings&tab=anki&popup=custom-api&ext=ready',
      size: [820, 720],
      crop: { x: 184, y: 0, width: 636, height: 540 },
      canvas: [1152, 648],
      offset: [-125, 0],
      fade: ['bottom'],
      fadeLength: 60,
      ready: '.k-settings-tabs',
      actions: [
        { click: { selector: '.k-settings-tab', text: 'Card enhancement' }, after: 500 },
        { waitFor: '#card-screenshot-enabled' },
        {
          run: `(() => {
            const sw = document.querySelector('#card-screenshot-enabled')
            if (sw && sw.getAttribute('aria-checked') !== 'true') sw.click()
          })()`,
          after: 500
        },
        { waitFor: '#card-screenshot-crop-bars' },
        {
          run: `(() => {
            const crop = document.querySelector('#card-screenshot-crop-bars')
            const row = crop?.closest('.k-settings-row, .k-row, [class*="row"]') ?? crop
            let scroller = row?.parentElement
            while (scroller && scroller !== document.documentElement) {
              const oy = getComputedStyle(scroller).overflowY
              if ((oy === 'auto' || oy === 'scroll') && scroller.scrollHeight > scroller.clientHeight + 4) break
              scroller = scroller.parentElement
            }
            if (scroller && row) {
              scroller.scrollTop += row.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 28
            }
          })()`,
          after: 350
        }
      ],
      marks: [
        { type: 'glow', target: { selector: '#card-screenshot-crop-bars', pad: 4 }, radius: 10 },
        {
          type: 'note',
          target: { selector: '#card-screenshot-crop-bars', pad: 4 },
          text: 'Trims letterbox, pillarbox & 3DS bars',
          side: 'right',
          offset: 70
        },
        {
          type: 'note',
          target: { selector: '[aria-label="Screenshot quality"]', pad: 4 },
          text: 'New High default, up to 2560 px',
          side: 'right',
          offset: 70
        },
        { type: 'glow', target: { selector: '#card-bold-word', pad: 4 }, radius: 10 },
        {
          type: 'note',
          target: { selector: '#card-bold-word', pad: 4 },
          text: 'Bolds the word in Yomitan API cards',
          side: 'right',
          offset: 70
        }
      ]
    },
    {
      id: 'game-audio',
      html: GAME_AUDIO,
      frame: 'bare',
      size: [760, 420],
      canvas: [1088, 612],
      ready: 'svg'
    },
    {
      id: 'shortcuts-controls',
      page: 'panel.html?window=settings&tab=controls&platform=windows&ext=ready',
      size: [820, 720],
      crop: { x: 184, y: 0, width: 636, height: 420 },
      canvas: [1024, 576],
      fade: ['bottom'],
      fadeLength: 56,
      ready: '.settings-page-scroll h2',
      actions: [
        {
          run: `(() => {
            const pad = {
              index: 0,
              id: 'DualSense Wireless Controller (STANDARD GAMEPAD Vendor: 054c Product: 0ce6)',
              connected: true,
              mapping: 'standard',
              buttons: Array.from({ length: 18 }, () => ({ pressed: false, touched: false, value: 0 })),
              axes: [0, 0, 0, 0],
              timestamp: performance.now()
            }
            navigator.getGamepads = () => [pad]
            window.dispatchEvent(new Event('gamepadconnected'))
          })()`,
          after: 400
        }
      ]
    },
    {
      id: 'linux-flatpak',
      html: LINUX_1_5,
      frame: 'bare',
      size: [760, 420],
      canvas: [1088, 612],
      ready: 'svg'
    }
  ],
  '1.4.0': [
    // reading-modes (slide 1) is a hand-made screen recording, not drawn here: its .webm, .mp4 and
    // .webp were encoded from it (1920×1080, cropped to 16:9), so a run of this script leaves them alone.
    {
      // Hooked text and OCR on one screen, drawn in the site's line-art style (the home page's
      // feature visuals): the dialogue comes from the hook, the name plate and the choices by OCR.
      id: 'hook-and-ocr',
      html: HOOK_AND_OCR,
      frame: 'bare',
      size: [660, 400],
      canvas: [1152, 648],
      offset: [-150, 0],
      ready: '.screen',
      marks: [
        { type: 'note', target: '.choices', text: 'Menus, HUD and choices, read by OCR', side: 'right', offset: 92 },
        { type: 'note', target: '.nameplate', text: 'Character names, read by OCR', side: 'right', offset: 512 },
        { type: 'note', target: '.dialogue', text: 'Dialogue, hooked from the game', side: 'right', offset: 76 }
      ]
    },
    {
      id: 'quick-shot',
      page: 'panel.html?window=log&auto=0',
      size: MAIN,
      crop: { x: 0, y: 120, width: 620, height: 340 },
      canvas: [1024, 576],
      offset: [-90, 0],
      fade: ['right'],
      fadeLength: 70,
      ready: '.src-quick-shot',
      marks: [
        // A spotlight: everything else dark, the button itself lit and ringed in the accent.
        { type: 'focus', target: { selector: '.src-quick-shot', pad: 3 }, radius: 10, dim: 0.62 },
        {
          type: 'note',
          target: { selector: '.src-quick-shot', pad: 3 },
          text: 'Shift+F7 · ⌘⇧9 on Mac',
          side: 'right',
          offset: 40
        }
      ]
    },
    {
      id: 'overlay-options',
      page: 'panel.html?window=log&overlay=1',
      size: [900, 680],
      crop: { x: 0, y: 250, width: 760, height: 430 },
      canvas: [1024, 576],
      fade: ['top', 'right'],
      fadeLength: 90,
      ready: '.src-overlay-options',
      actions: [{ click: '.src-overlay-options', after: 600 }],
      marks: [
        { type: 'glow', target: { selector: '.src-overlay-options', pad: 0 }, radius: 8 },
        { type: 'glow', target: { selector: '.src-pop', pad: 0 }, radius: 10 }
      ]
    },
    {
      id: 'flatpak',
      html: LINUX_PACKAGES,
      size: [740, 450],
      canvas: [1088, 612],
      ready: '.wrap'
    },
    {
      // Agent scripts, both halves: the sidebar's Hook set to a game's Agent script (left), and
      // Settings → Text Hooker, where they are turned on and your own scripts are listed (right).
      id: 'agent-scripts',
      html: AGENT_SCRIPTS,
      frame: 'bare',
      size: [1100, 560],
      canvas: [1280, 720],
      ready: '#settings',
      settle: 2500,
      actions: [
        { waitFor: { in: '#settings', selector: '#th-custom-scripts' } },
        { waitFor: { in: '#sidebar', selector: '.src-hook-trigger' } },
        {
          run: `document.querySelector('#settings').contentDocument.querySelector('#th-custom-scripts').scrollIntoView({ block: 'center' })`,
          after: 300
        },
        { click: { in: '#settings', selector: '#th-custom-scripts' }, after: 600 },
        {
          click: { in: '#settings', selector: '[role="alertdialog"] button, .k-dialog button', text: 'Turn on' },
          after: 900
        },
        {
          run: `document.querySelector('#settings').contentDocument.querySelector('.th-custom-scripts').scrollIntoView({ block: 'end' })`,
          after: 600
        },
        // Last, so nothing closes it: the sidebar's Hook select open on the game's Agent script.
        { click: { in: '#sidebar', selector: '.src-hook-trigger' }, after: 800 }
      ],
      marks: [
        {
          type: 'glow',
          target: { in: '#sidebar', selector: '.src-hook-menu [role="menuitem"]', index: 0, pad: 0 },
          radius: 6
        },
        {
          type: 'note',
          target: { in: '#sidebar', selector: '.src-hook-menu [role="menuitem"]', index: 0 },
          text: 'Hook with the game’s script',
          side: 'top',
          offset: 150
        },
        { type: 'glow', target: { in: '#settings', selector: '.th-custom-scripts', pad: 2 }, radius: 10 },
        {
          type: 'note',
          target: { in: '#settings', selector: '.th-custom-scripts', pad: 2 },
          text: 'Or write your own',
          side: 'bottom',
          offset: 30
        }
      ],
      // Big enough to read: one window at a time, its label underneath, then the other.
      video: {
        act: true,
        from: { hidden: true },
        lead: 0,
        poster: 1200,
        crossfade: 400,
        film: [
          { camera: { target: '.left', zoom: ZOOM, fy: 0.6 }, ms: 17, after: 300 },
          {
            glow: HOOK_ITEM,
            radius: 6,
            note: { target: HOOK_ITEM, text: 'Hook with the game’s Agent script', side: 'bottom', offset: HOOK_NOTE },
            after: 3400
          },
          { clear: true, after: 600 },
          { camera: { target: '.right', zoom: ZOOM, fy: 0.6 }, ms: 1100, after: 300 },
          {
            glow: SCRIPTS,
            radius: 10,
            note: { target: SCRIPTS, text: 'Or write your own, in Settings → Text Hooker', side: 'bottom', offset: 30 },
            after: 3400
          },
          { clear: true, after: 600 },
          { camera: { target: '.left', zoom: ZOOM, fy: 0.6 }, ms: 1100, after: 0 }
        ]
      }
    }
  ]
}
