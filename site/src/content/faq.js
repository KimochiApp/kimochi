/**
 * The FAQ: /faq shows every question, the home page the first HOME_FAQ_COUNT, and /faq's FAQPage
 * JSON-LD is built from the same text (src/lib/seo.js). Every answer uses only facts already on
 * the site, and opens with the direct answer so it can be quoted on its own.
 *
 * `a` is the answer's paragraphs (plain text: it also goes into JSON-LD). `links` are shown after
 * it. `todo` is what Hamish still has to supply or confirm: shown on the page in the dev server
 * only, marked TODO(hamish).
 *
 * @typedef {{ href: string, label: string }} FaqLink
 * @typedef {{ id: string, q: string, a: string[], links?: FaqLink[], todo?: string }} FaqItem
 */

import { docsUrl } from '../lib/docs.js'

/** How many questions the home page shows. */
export const HOME_FAQ_COUNT = 7

/** @type {FaqItem[]} */
export const FAQ = [
  {
    id: 'what-is-kimochi',
    q: 'What is Kimochi?',
    a: [
      'Kimochi is a free, open-source desktop app that helps you read the language you’re learning in games, visual novels, manga and more. It was built for Japanese, and can now be set to other languages too (experimental). It captures the text on your screen with OCR, can draw that text back over whatever you’re reading as an overlay, and lets you hover any word to look it up in your favourite dictionary and save it to Anki.'
    ]
  },
  {
    id: 'who-is-it-for',
    q: 'Who is Kimochi for?',
    a: [
      'Kimochi is for anyone learning a language by reading the games, visual novels and manga they enjoy, especially Japanese. It started as the tool its maker, Hamish Macpherson, wanted for his own Japanese games and manga.'
    ]
  },
  {
    id: 'languages',
    q: 'Which languages does Kimochi support?',
    a: [
      'Japanese, fully: it is what Kimochi was built for and the default. As of November 2026 you can also set Kimochi to any of 48 other left-to-right languages, including Korean, Chinese, Spanish, French, German, Portuguese, Russian, Thai and Vietnamese. These are experimental, so expect rough edges and tell us what you find. Right-to-left languages such as Arabic and Hebrew are not supported yet.',
      'Some features stay Japanese-only for now: the MeikiOCR, Manga OCR and VOCR6 engines, the 10ten dictionary, read aloud, word audio, and the furigana and pitch-accent card fields. Use Yomitan (or experimental OwOtan on Windows and macOS) with dictionaries for your language. Hachidori reads about twenty languages besides Japanese, including Korean, Chinese, Spanish, French and German, each with its own dictionaries; that is experimental too. Translations and AI explanations are always in English.'
    ],
    links: [{ href: 'https://discord.gg/vdMge6TBZQ', label: 'Tell us how it reads your language on Discord' }]
  },
  {
    id: 'how-does-it-work',
    q: 'How does Kimochi work?',
    a: [
      'Pick a window or screen (a game, a manga reader, a video player), and crop it if you like. Press Scan, or turn on Auto OCR. The text shows up in Kimochi’s Log, and over the window if the overlay is on. Then hover a word to look it up, hear it, or save it. Every line is kept in a Log you can scroll back through, with a separate session for each game, book or series.'
    ],
    links: [{ href: docsUrl('/quick-start/'), label: 'Quick start in the docs' }]
  },
  {
    id: 'price',
    q: 'Is Kimochi free? What does Kimochi Cloud cost?',
    a: [
      'Yes, Kimochi is free forever, with no account and no limits on the core app: the overlay, Auto OCR, on-device and online OCR engines, the Log, Sessions, reading stats, the Notebook, dictionaries, one-click Anki cards and Gaming Mode.',
      'Kimochi Cloud is optional and, as of October 2026, costs US$6 a month, US$60 a year (two months free, so $5 a month), or US$125 once for lifetime. It adds in-app translation, AI explanations, ElevenLabs read-aloud, Google Vision cloud OCR and sync across devices, with a 14-day free trial.'
    ],
    links: [{ href: '/#cloud', label: 'Plans on the home page' }]
  },
  {
    id: 'platforms',
    q: 'Which platforms does Kimochi run on?',
    a: [
      'As of December 2026, Kimochi runs on macOS 14 or later on Apple silicon (an Intel Mac build is planned), Windows 10 22H2 or later (x64 and ARM64) and Linux (x64 and ARM64, as an AppImage, .deb or Flatpak), and has a Gaming Mode for the Steam Deck. macOS support is the most mature. On Linux, Kimochi lists your windows itself on GNOME, KDE Plasma 6 (including the Flatpak), Hyprland, Sway 1.12+, COSMIC and Niri; the overlay is tested on KDE Plasma 6, Hyprland (Omarchy), Niri, Sway and GNOME 46 to 51; Look up on hover works on Wayland; and compositors with xx-hotkey-v1 (Hyprland 0.57+, niri, FlakeWM) handle global shortcuts directly without a portal dialog.'
    ],
    links: [
      { href: '/download/linux', label: 'Installing on Linux and Steam Deck' },
      { href: '/linux-steam-deck-text-hooker', label: 'Text hooking on Linux and Steam Deck' },
      { href: docsUrl('/install/'), label: 'Installation guide' }
    ]
  },
  {
    id: 'privacy',
    q: 'Does Kimochi send my screen to the cloud? Is it private?',
    a: [
      'Only if you choose an online OCR engine. Kimochi has no analytics, telemetry, crash reporting or ads.',
      'Google Lens (the default engine) and Kimochi Cloud OCR send the captured region for recognition. The other engines run locally. The privacy policy lists what each feature sends.'
    ],
    links: [{ href: '/privacy', label: 'Privacy policy' }]
  },
  {
    id: 'account',
    q: 'Do I need an account?',
    a: [
      'Only for Kimochi Cloud: cloud OCR, read aloud, translation, AI explanations and sync. You can sign up with email, Google or Discord, and you can download or delete everything from your account page.'
    ],
    links: [{ href: docsUrl('/cloud/'), label: 'Accounts and plans' }]
  },
  {
    id: 'engines-and-dictionaries',
    q: 'Which OCR engines and dictionaries does Kimochi support?',
    a: [
      'OCR engines: Google Lens (the default, online), Screen AI (Chrome’s on-device OCR, fast and accurate), PaddleOCR (on device), Apple Live Text (macOS, built in), OneOCR (Windows, built in), Kimochi Cloud OCR, and for Japanese also MeikiOCR (GPU), Manga OCR (tuned for manga) and VOCR6 (tiny 3.6 MB CPU model for visual-novel dialogue boxes). Kimochi lists only the engines that read the language you chose.',
      'Dictionaries: a built-in copy of Yomitan with your own dictionaries, experimental OwOtan (Windows and macOS, faster dictionary store), or the Yomitan in your browser through the Yomitan API. Hachidori is built in too, for Japanese and (experimentally) about twenty other languages, and so is 10ten for Japanese.'
    ],
    links: [
      { href: docsUrl('/reading/ocr-engines/'), label: 'OCR engines' },
      { href: docsUrl('/lookups/dictionaries/'), label: 'Dictionaries' }
    ]
  },
  {
    id: 'anki-and-texthookers',
    q: 'Does Kimochi work with Anki and texthookers?',
    a: [
      'Yes. Kimochi adds cards to Anki (and Manatan SRS) through the AnkiConnect add-on, and can attach sentence audio, a sharper screenshot (with quality control and automatic black-bar cropping) and a bolded word in the sentence (Yomitan API). Choose Hook on a game’s source card to read its text straight from the game — via LunaHook, Textractor, or Agent scripts (including emulated console games and your own custom scripts, on Windows, Linux/Steam Deck including gamescope and ARM64 under Box64/FEX, and macOS) — while OCR other text still reads menus, names and HUD elements around it. Audio hooking (on by default in Settings → Anki → Card enhancement) grabs the game’s own voice line without music or sound effects; otherwise, with a game window selected, Kimochi records only that game’s audio on macOS, Windows and Linux, falling back to system audio only for whole-screen captures. If you already run your own texthooker, set a game’s Text mode to Clipboard or WebSocket for the full overlay card, or choose Text only for a plain Log. owocr’s output works too.'
    ],
    links: [
      { href: docsUrl('/lookups/anki/'), label: 'Anki' },
      { href: docsUrl('/reading/text-hooker/'), label: 'Text hooking' },
      { href: '/linux-steam-deck-text-hooker', label: 'Text hooking on Linux and Steam Deck' },
      { href: docsUrl('/reading/texthookers/'), label: 'Texthookers' }
    ]
  },
  {
    id: 'obs-and-extensions',
    q: 'Do I need OBS or a browser extension?',
    a: [
      'No. Kimochi has built-in screen and window capture with a crop region, and Yomitan is built in. You can use the Yomitan in your browser through the Yomitan API. The Kimochi browser extension is only for reading pictures on web pages.'
    ]
  },
  {
    id: 'alternatives',
    q: 'How is Kimochi different from GameSentenceMiner, owocr or YomiNinja?',
    a: [
      'Kimochi puts capture, OCR, the overlay, a log, Yomitan, Anki and a notebook in one app, and works with a controller. GameSentenceMiner is great, and it’s better if you want more advanced features and control. owocr is a nice CLI too if you prefer a more minimal setup. YomiNinja is a free, open-source overlay with Yomitan and 10ten built in, but it hasn’t been very actively developed.'
    ],
    links: [{ href: '/compare', label: 'How Kimochi compares' }]
  },
  {
    id: 'controller',
    q: 'Can I use Kimochi with a controller or on the Steam Deck?',
    a: [
      'Yes. In Steam Deck Gaming Mode, press R4 (the upper right back button) to open Kimochi’s controller menu and scan (or open hooked text directly with Read along), step to a word with the D-pad to see its dictionary entry, and press B to go back to the game. External Bluetooth and USB controllers work in Gaming Mode too, such as when docked to a TV. With another controller, click both sticks (L3 + R3) to open the menu; on Windows, DualSense controllers are read directly over USB and Bluetooth (including the touchpad click and mic button). Shortcuts & Controls lists every command in one place with its keyboard and controller bindings, and you can customize up to 8 radial menu actions (including Pause and Quick Shot), their order and colours. With a DualSense or DualShock, Kimochi shows PlayStation button names (✕ ○ □ △, L1/R1). The dictionary can also fill the screen, which is easier to read on a TV or handheld.'
    ],
    links: [{ href: docsUrl('/controller/'), label: 'Controller and Gaming Mode' }]
  },
  {
    id: 'open-source',
    q: 'Is Kimochi open source? Where is the code?',
    a: ['Yes. Kimochi is free and open source under the GPL-3.0 licence, and its source is on GitHub.'],
    links: [{ href: 'https://github.com/hamstu/kimochi', label: 'Kimochi on GitHub' }]
  },
  {
    id: 'mobile',
    q: 'Does Kimochi work on phones or tablets?',
    a: [
      'Not yet. Kimochi is a desktop app for macOS, Windows and Linux, plus Gaming Mode on the Steam Deck. Phones and tablets may come later.'
    ]
  },
  {
    id: 'discord',
    q: 'Is there a Kimochi community?',
    a: [
      'Yes, Kimochi has a Discord server. Come share what you’re reading, ask for help, suggest features and hear about new releases first. Hamish is there too.'
    ],
    links: [{ href: 'https://discord.gg/vdMge6TBZQ', label: 'Join the Discord' }]
  },
  {
    id: 'feedback',
    q: 'How do I report a bug or give feedback?',
    a: [
      'Ask in Kimochi’s Discord, where Hamish and other readers can help, or open an issue on Kimochi’s GitHub repository.'
    ],
    links: [
      { href: 'https://discord.gg/vdMge6TBZQ', label: 'Join the Discord' },
      { href: 'https://github.com/hamstu/kimochi/issues', label: 'GitHub issues' },
      { href: docsUrl('/help/troubleshooting/'), label: 'Troubleshooting' }
    ]
  }
]
