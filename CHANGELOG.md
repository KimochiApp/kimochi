# Changelog

What changed in each release of Kimochi, newest first. The app shows this in **What's new**.

Add lines under **Unreleased** as you merge work; `npm run release -- <version>` moves them under
the new version with the date. Format: [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Headings inside a version are optional: `### Added`, `### Changed`, `### Fixed`, `### Removed`.

## [Unreleased]

### Fixed

- **Filter out furigana and small text** now works with Google Lens and other engines that read whole paragraphs. Before, the readings stayed in the text, in front of the line they belong to ("はいたつ たつじん 配達の達人"), in the Log and on Anki cards too. With engines that read line by line, it no longer keeps every reading when a screen has more of them than lines of text.

## [1.6.2] - 2027-01-01

### Changed

- **The Fushi app connects a new way, so connect it once more after updating.** Kimochi now uses the same connection as Fushi's browser extension. In Fushi's settings, under **Local services**, turn on **Fushi API server**, then paste its API key in Kimochi's Settings → **Dictionary** if it asks for one. Pop-ups now use the colours, size and columns you chose in Fushi, the sound button is back, and you can change the port. The sync server Kimochi 1.6 used is no longer needed. Dictionary pictures don't show with the Fushi app for now, because Fushi doesn't offer them over this connection yet; they still work with a Fushi Server. Thanks to foob2483 for the report!

### Fixed

- **Fushi Server:** pop-ups have their sound button again.
- **Fushi cards without a screenshot:** with **Enhance with screenshot** off in Settings → Anki, Kimochi no longer gives Fushi a screenshot for the card. Thanks to foob2483 for the report!
- **Fushi cards' sentence** is only the text you were reading. It could also hold hidden text from Kimochi's own menus and hints. Thanks to foob2483 for the report!
- **Fushi pop-ups on Linux** scroll all the way back up. The top could stay cut off. Thanks to foob2483 for the report!

## [1.6.1] - 2026-12-29

### Fixed

- **Windows in Parallels and other virtual machines:** Kimochi no longer crashes when the virtual machine resumes after being suspended, and it goes on reading the game's window by itself. Before, even when it didn't crash, it could stop seeing the game until you picked the window again. Thanks to カール for the report!

## [1.6.0] - 2026-12-28

### Text Hooker 🪝

- **Agent scripts update on their own.** When a game's patch breaks its [community script](https://github.com/0xDC00/scripts), Kimochi now gets the fix as soon as it's out, without waiting for a Kimochi release. Settings → **Text Hooker** shows which scripts you have, with **Check for updates**, and **Update automatically** can be turned off.
- **Updated community Agent scripts**, including a fix for *WITCH ON THE HOLY NIGHT* (Steam) 1.2 and scripts for more games.

### Dictionaries & Card Mining 📚

- **Fushi app support & card enhancement.** Kimochi now connects to the **Fushi app** on your computer by default, and you can switch to a **Fushi Server** in Settings → Dictionary. Turn on Fushi's sync server, choose **Connect** in Kimochi, and approve it in Fushi (the PIN box only appears when Fushi shows a PIN). Card enhancement—sentence audio, screenshots and tags—now works for cards Fushi adds to Anki on this computer. Pop-ups also keep a steady size and can be resized, **Open in Anki** works, Kimochi says why a card wasn't added, and a connected Fushi app no longer shows as refused. Thanks to foob2483 for the report!
- **Yomitan API: full Lapis, Kiku & Manatan Anki fields.** Cards now get every field, including word furigana (`furigana` and `furigana-plain`, thanks to Oreoezi!), one dictionary's definitions (`single-glossary-…`), a main definition (`main-definition`) with the rest under Glossary, your selected text, pitch accent positions and categories, frequency sort rank, and the **session's name** (`session-name`). Field mappings imported from Yomitan fill these too. If you set mining up with **Detect**, run it again (**Settings → Anki → Mining**) to use the new fields.

### Linux & Steam Deck 🐧

- **Windows game hooking works again.** Fixed a regression in 1.5.7 where hooking a Windows game on Steam Deck or Linux could crash the game or fail with "Could not run the hook helper with the game's Wine". Thanks to Hector for the report!
- **Hyprland:** dictionary pop-ups now work over games that keep the mouse inside their window, as many Proton and Wine games do. Before, their buttons (including Add to Anki) and scrolling went to the game instead, and clicking away didn't close them.

### Windows 🪟

- **Custom CSS `user-select: all` in dictionary pop-ups.** Clicking an element styled with `user-select: all`—such as a dictionary's name tag—selects all of its text again, so Anki handlebars that read the selected text get it. Thanks to ななほし for the report!
- **Clearer WebView2 startup errors.** When Microsoft Edge WebView2 (which draws Kimochi's windows) can't start, Kimochi now tells you why and what to try instead of closing without a word.

### Other fixes

- **Settings → Overlay and Shortcuts & Controls:** scrolling to the bottom no longer slides the whole page up and leaves the window empty when system animations are turned off (on Windows, **Animation effects**). Thanks to luischerub for the report!

## [1.5.7] - 2026-12-25

### Added

- New experimental dictionary engine: **Fushi**. If you run a [Fushi](https://github.com/hajisensai/Fushi) server, or share your library from the Fushi app, Kimochi can look words up with its dictionaries in Fushi's own pop-up, with its pictures, word audio, pitch accents and card mining. Choose it in Settings → Dictionary, or when you first set Kimochi up, enter the server's address, and connect with the PIN it shows. Thanks to foob2483 for the idea!
- Controller **Recent text**: pressing A (or clicking) on a line now opens a menu with the Log's line actions: **Read words**, **Copy**, **Read aloud**, **Translate** (the English shows under the line) and **Delete line** (press A twice). B closes the menu. Thanks to vicky for the idea!

### Fixed

- Windows: hooking a game no longer fails with "VCRUNTIME140.dll was not found" on PCs without Microsoft's Visual C++ Redistributable. Thanks to zen for the report!
- Linux: dictionary pop-ups now follow Kimochi's **Appearance** setting when it differs from your desktop's. With Kimochi set to Dark on a light desktop, they came up white after Kimochi started.
- **Nintendo controllers** now match the letters printed on them. On a Switch Pro Controller and other Nintendo-style pads, A and B, and X and Y, were the wrong way round, so **B** selected and **A** went back. Now **A** selects and **B** goes back, and the other buttons go by their Nintendo names too: **L**, **R**, **ZL**, **ZR**, **Minus** and **Plus**. If you'd set a shortcut on A, B, X or Y with one of these pads, it's now on the button with that letter. Thanks to Hilichiu for the report!
- Game Mode: after Read along with the Full screen dictionary, Yomitan's and OwOtan's pop-up goes
  back to its normal size instead of staying as large as the full-screen one.
- Steam Deck and Bazzite: **Notebook** cards now show in Gaming Mode, over the game and in the Log. Before, looking up a Notebook name or term there showed nothing unless the dictionary was set to full screen. The **Yomitan API**'s pop-ups, which had the same problem, show there too. Thanks to Sayash for the report!
- Gaming Mode (Steam Deck, Bazzite and other SteamOS-like systems): the editor for choosing the OCR area now shows every time you open it. After its first use it could open invisibly: it reacted to buttons, but nothing of it was on the screen. Thanks to Sayash for the report!
- Command line: `kimochi overlay hide` now also closes Read along or the controller menu. Before, the overlay could come straight back and keep the controller.
- **GNOME 49, 50 and 51**: the overlay works again. Text boxes didn't appear over the game, or flashed up and vanished, so nothing could be looked up there.
- Linux (X11): the **Space** key works in other apps again after a Quick Shot or selecting a region, and so does the **Right arrow** after the radial menu. Kimochi used to hold on to them, often until you closed it. Thanks to NekoNyaa for the report!
- Changing the dictionary while a Quick Shot, the region editor or the radial menu is open no longer leaves Escape, Enter, Space or the arrow keys taken from your other apps.

## [1.5.6] - 2026-12-23

- Steam Deck: with the Deck connected to a TV or monitor in Gaming Mode, text boxes, the controller's cursor, the radial menu and the dictionary pop-up no longer appear twice, one copy smaller or shifted. They now line up with the game on external displays, including 4K TVs, and follow along when you dock or undock while Kimochi is running. Thanks to Nikachu for the report!
- macOS: the **Nintendo Switch Pro Controller** now works, over Bluetooth and USB-C. Before, Kimochi listed it but saw no presses over Bluetooth, and random ones over USB-C. Thanks to Hilichiu for the report!

## [1.5.5] - 2026-12-23

- **Settings** is quicker to read: descriptions on every page are much shorter and to the point. Nothing about how the settings work has changed
- New **Underline Notebook entries** setting in Settings → Overlay → Overlay appearance. Turn it off to hide the underlines on the overlay and in the full-screen dictionary; pointing at a Notebook name or term still opens its card. Thanks to Hilichiu for the idea and the code!
- Pointing at a **Notebook** name or term on the overlay no longer draws a box around it. It's now marked like any other word: with Hover card appearance set to Transparent, it's outlined only while it's being looked up, and only if **Outline the word being looked up** is on. Thanks to Hilichiu for the report and the code!
- Windows: leaving a lookup with the controller now gives the game its focus back more reliably. Sometimes the overlay closed but the game ignored the controller until you clicked it with the mouse, and every lookup after that ended the same way
- Linux (Wayland): the mouse can now always reach what the radial menu opens: Recent text, the Text Hooker's settings and Read along with its dictionary pop-up. In games that keep the mouse inside their window, the pointer used to stop at their edges. Clicking outside them now closes them, and that click doesn't reach the game. Thanks to foob2483 for the report!
- Linux (Wayland): the Quick Shot and crop area box now follows the mouse as you draw, move or resize it. On Niri, and on other desktops where Kimochi can't read the Shift key, it stood still until you let go. Thanks to foob2483 for the report!

## [1.5.4] - 2026-12-22

- **Notebook** names and terms now show in the overlay: they're underlined, in your highlight colour, in the game's text and on the Text Hooker's card, and each one is looked up as a single word, even if no dictionary has it. Point at one with your lookup key, or step to it with a controller, and its Notebook card opens instead of the dictionary pop-up. It works with every dictionary, and in the full-screen dictionary too
- Linux (Wayland): the mouse can now always reach the radial menu. In games that keep the mouse inside their window, the pointer used to stop at the edge of the menu if it was outside when the menu opened. Clicking outside the menu now closes it, and that click doesn't reach the game. Thanks to foob2483 for the report!
- Windows: the mouse wheel over a dictionary pop-up now always scrolls the pop-up, with every dictionary, and the pop-up's scrollbar and its arrows work too. If your game still advances when you scroll or click in a pop-up, turn on the new **Stop pop-up scrolling from advancing the game** in Settings → Overlay. It's off by default because the pop-up takes focus while the pointer is on it, and some games pause, mute or minimize when that happens. Thanks to everyone who reported this!
- **Pre-fetch lookups** (Settings → Dictionary → Yomitan API) now works in Hook mode too: the words of a hooked line start loading as soon as the Text Hooker's card shows it, so their pop-ups open faster. Before, only text read with OCR was pre-fetched.
- Linux and Steam Deck: the **Steam Controller**'s back buttons (**L4**, **R4**, **L5**, **R5**) and trackpad clicks can now be used for shortcuts, over Bluetooth, USB or its Puck. Before, Kimochi only saw the A, B, X or Y that Steam's layout turned them into. The original Steam Controller's two grips work too, by cable or its wireless receiver
- Linux: back buttons on the Xbox Elite, DualSense Edge and Switch 2 controllers can be used for shortcuts where your Linux version reports them
- Steam Deck Gaming Mode: opening the radial menu from an external controller no longer pauses the Steam input that controller depends on

## [1.5.3] - 2026-12-21

- Linux (Hyprland 0.57 and later, niri, and other desktops with `xx-hotkey-v1`): setting or clearing a shortcut no longer brings up the desktop's "Global Shortcuts" dialog. Any key can now be a shortcut there, Pause, keypad and media keys included, with or without modifiers. If the desktop won't take a key, Settings shows its reason under that shortcut. Thanks to foob2483 for the report and the idea!
- **Manatan SRS:** cards mined with sentence audio or a screenshot keep their word, definition and sentence. Before, adding the audio or the picture wiped every other field, so a card could end up holding nothing but its sound. Thanks to Psylia for the report!
- Linux (niri and other Wayland desktops): the Text Hooker's card no longer stays on screen over other apps or over Kimochi's own window after you switch away from the game. It hides while the game isn't in front and comes back when you return to it. Thanks to foob2483 for the report and the video!
- Linux (AppImage): fixed Kimochi sometimes using a gigabyte of memory a second, until the system closed it, after a Yomitan API pop-up played word audio. Thanks to Serevian and untir for the reports and debug logs!

## [1.5.2] - 2026-12-20

- New **Pin over full-screen games** setting in Settings → General → Full-screen games. Turn it off to keep Kimochi behind a full-screen game instead of on top of it; the overlay and dictionary pop-ups still show over the game. Thanks to Hilichiu for the idea and the code!
- Linux: on Hyprland 0.57 and later, niri (after 26.04) and FlakeWM, Kimochi's global shortcuts now go straight to the compositor through the new `xx-hotkey-v1` Wayland protocol, with no portal or config binds involved. Other desktops work as before, and a key the compositor won't give is bound the old way. Thanks to foob2483 for the suggestion!

## [1.5.1] - 2026-12-19

### Fixed

- Restored local dictionary audio playback in Yomitan and local and online word audio on new Anki cards. Thanks to Hilichiu for the report and fix!
- Auto OCR now stays on (or off) after you quit and reopen Kimochi. Thanks to Hilichiu for the report and fix!

## [1.5.0] - 2026-12-19

### Card Mining & Sentence Audio 🔊

- 🔊 **Game-only sentence audio on Linux and Windows too.** With a game's window selected, your music, calls and other apps stay out of your cards' audio, as they already did on Mac—including Wine desktops running under Box64 or FEX on ARM Linux. It switches over as soon as the game makes a sound; if Kimochi can't tell which sound is the game's (or when capturing a whole screen), it keeps recording all system audio as before. Thanks to foob2483 for the idea!
- 🔊 **Faster, more reliable game voice clips.** The first line after Kimochi starts gets its audio (no longer arriving before the setting is read), and the first voiced line of a game Kimochi hasn't learned yet gets the game's own voice clip within seconds instead of waiting up to two minutes while scene music plays. Games that type their text out slowly, voice only some lines, or have lines clicked through early now get their voice clips sooner too.
- 🖼️ **Sharper card screenshots & quality control.** Pictures on your Anki cards are now larger and less compressed, with a new **Screenshot quality** slider in Settings → Anki → Card enhancement from **Low** to **Highest**. The new default is **High**; choose **Standard** for the smaller files cards had before. Applies from your next scan. Thanks to Hilichiu for the idea!
- 🖼️ **Automatic black-bar cropping.** Card screenshots now trim letterbox bars above and below, pillarbox bars beside a 4:3 game, or both (such as around a 3DS game's two screens), while leaving dark scenes and fades whole. It's on by default; turn it off with **Crop black bars** in Settings → Anki → Card enhancement. Thanks to 7.hoshi for the idea!
- 🅱️ **Bold mined word in the sentence.** Cards from the Yomitan API pop-up now bold the word you looked up in their sentence, right where you found it and as it's written there (食べました, not 食べる). On by default; toggle with **Bold the word** in Settings → Anki → Card enhancement (built-in Yomitan and Hachidori fill in their own sentences). Thanks to foob2483 for the idea!

### Text Hooker 🪝

- 🪟 **Hook games shown through another app's window.** Windows games upscaled with **gamescope** on Linux (including Proton games inside gamescope on Steam Deck) are found and hooked automatically. For anything else (such as **ShaderGlass**), choose **Hook** in the source's Text menu to pick the game's process, or turn on **Custom hook process** in Settings → Text Hooker → the app → Hooking; **Choose process** shows the game under its own name and hides Kimochi's helpers. Kimochi remembers the game by its program name and hooks it whenever that window is chosen; while hooking, Hook's submenu lets you change or reset the process or open hook settings.
- 🦾 **Text hooking on ARM Linux & Wine desktops.** Windows games running in Wine under Box64 or FEX (such as on an Asahi Mac, a Raspberry Pi or an ARM laptop) can now be hooked like on any other Linux PC, and choosing a **Wine desktop** window (`explorer /desktop=…`) hooks the game running inside it.
- ✨ **Better automatic hook selection.** Choosing the hook automatically now works without a downloaded OCR model when your OCR engine is Google Lens (the default on a fresh install), picks the game's text from the first line it reads, and matches full-width and half-width variations (７Ｆ and 7F). Where no engine can read the window, it now says so and points you to Settings → OCR.
- **LunaHook 12.1.4.9 & card fixes.** Updates LunaHook to 12.1.4.9 so CatSystem2 visual novels (カミカゼ☆エクスプローラー！ and others) no longer lose text between multiple furigana groups (names like 速瀬慶司 stay whole). Holding **Shift** over the Text Hooker card now opens the Yomitan API pop-up, switching dictionary keeps the current line showing instead of hiding it until the next line, and with a **Transparent** card a line just above the hooked one can be looked up again instead of being blocked by the card's edge.

### Shortcuts & Controllers 🎮

- ⌨️ **Every command in one place.** **Shortcuts & Controls** now lists every command together—grouped as **Scan**, **Read**, **Pause** and **Open**—each with its keyboard shortcut and controller button. Commands previously tucked inside the radial menu's editor (like **Read along**) sit right in the list, the radial menu editor shares the same shortcuts, **Quick Shot** can now go in the radial menu, and the menu holds up to 8 items with a count of how full it is.
- 🎮 **Steam Deck Gaming Mode.** External Bluetooth and USB controllers (for example with the Deck docked to a TV) can now be bound to shortcuts and fire them—Kimochi reads whichever controller you press and returns to the Deck as soon as you use it. With Text Hooker on, **Scan & read along** now opens the current line (press **B** to return to the game), pressing controller buttons in Kimochi no longer pops up a touch reminder, and the Flatpak keeps Read along and the radial menu open instead of closing them after a second.
- 🎮 **Windows: direct DualSense support.** Kimochi now reads the **DualSense** directly over USB and Bluetooth, including while Steam is running or a game has focus, and lets you bind the touchpad click and (when the controller sends it) the mic button. Thanks to @Zureteiru!

### Performance ⚡

- ⚡ **Faster startup, capture and lookups.** Faster Log and dictionary startup (reusing verified extension assets) with less idle UI and disk work; shared and streamed capture frames with faster pixel conversion across OneOCR, Google Lens, Screen AI and VOCR; reused overlay nodes across Auto OCR scans; and snappier dictionary hover, pop-up rendering and media delivery.

### Overlay, OCR & Dictionaries 📖

- 🔁 **Auto OCR stays on across sources.** Closing the window you were reading or switching to another source now pauses Auto OCR and carries on with the next source you choose, instead of turning itself off each time.
- 🔍 **Steadier Auto OCR around blinking prompts.** A game blinking its "next" arrow at the end of a line no longer flickers the overlay's text on and off or makes Kimochi re-read the same line on every blink.
- 🎨 **Selected word box matches your highlight colour.** The box around the selected word on the overlay (Read along, and the outline over a looked-up word on Transparent text) now takes your highlight colour, with a thinner line and less rounded corners.
- **Pop-up fixes.** Closing a dictionary pop-up always clears the highlighted word selection, and **10ten** on the overlay no longer closes on the next mouse move after letting go of Shift (it stays open until you click away, as Hachidori's does).

### Linux & Flatpak 🐧

- 📦 **Flatpak parity with the AppImage.** Text hooking now works from the Flatpak (including Wine desktops and Windows games under Box64 or FEX), hooked game voice clips (✨ in the Log) open reliably again instead of falling back to recordings, and on **KDE Plasma** the Flatpak lists windows, captures your chosen game without the system share dialog, and keeps the overlay following that window. After **Restart to update**, the Flatpak reopens right away instead of waiting ~20 seconds, and `kimochi status` reports the host process id instead of the sandbox id.
- 🔊 **Hachidori pronunciations & AVIF images on Linux.** Hachidori's default **Speech** source now speaks through your system's speech-dispatcher (as Firefox and Chrome do), or cleanly falls through to your next audio source where there is no system voice (such as on Steam Deck); Ogg recordings (like the Local Audio Server add-on) now play in the AppImage; and AVIF dictionary pictures (such as 例解学習国語辞典) now render on Linux WebViews without native AVIF support.
- 🐧 **GNOME overlay & pop-up stability.** The overlay and Text Hooker card no longer blink on every scan (including around blinking text cursors), open dictionary pop-ups stay open through new readings, the card stays up when OCR finds no text or when switching to Kimochi (unless covered), card style and size changes take effect at once, turning off OCR other text (with Auto align off) keeps the card visible, and one click anywhere outside Hachidori's or 10ten's pop-up closes it.
- 🐧 **Hyprland:** On Omarchy's floating workspaces, floating Kimochi windows no longer get a second desktop title bar, and Kimochi's title bar adds a button to tile or float the window. **Look up on hover** is no longer locked on at launch—Kimochi sees Shift from your first press.
- 🐧 **Niri & Sway:** Wine and Proton games are recognised as themselves (not `xwayland-satellite`) so text hooking finds them; holding **Shift** looks up words and drags the Text Hooker card over Wine/Proton games; the overlay follows moved windows on Niri and Hyprland (including Niri Flatpak; switch the game to floating on older Niri versions); and on desktops where Kimochi can't read Shift, Hachidori hover cards show reliably and 10ten pop-ups stay open when you move the pointer onto them.
- 🐧 **KDE Plasma (Wayland):** **Open Kimochi** in the tray and `kimochi open` bring the window to the front, and pressing **Shift** with the pointer at rest on a word opens 10ten's pop-up.
- **Wayland & X11 fixes.** Capturing on Niri Flatpak and other GPU-only compositors falls back to DMA-BUF instead of failing immediately with "The shared screen or window has closed"; with Auto OCR off on Wayland, the Text Hooker card shows as soon as a line is hooked; stopped screen or window shares release straight away; dictionary pop-ups on X11 (Cinnamon, Xfce, MATE and others) scroll with the mouse wheel and allow text selection; and scrolling a pop-up or the Log with the mouse wheel no longer opens stray lookups.

### Mac 🍎

- 🪟 **Full-screen CrossOver & Wine games.** The overlay and dictionary pop-up now show over **CrossOver** and Wine games set to full screen in the game's own settings. Thanks to Hilichiu for the report!
- 🖥️ **Reliable display capture & numbering.** Scanning a whole display now reads the game or app on screen (no longer blacking out where Kimochi sits behind it) and keeps scanned text up when returning to the game. Displays are numbered 1, 2, 3 by what's connected—so an iPad second display stays **Display 2** and keeps its crop area across reconnects—and Retina full-screen captures of **Parallels Desktop** (and similar apps) no longer leave a black strip on the right.
- 📖 **Crisper dictionary icons.** Small icons some dictionaries use, such as 一 二 三 四 in 三省堂国語辞典, now appear light on dark themes and proper black on light themes in Yomitan's pop-up and search.

## [1.4.0] - 2026-12-10

### Reading & Text Hooker 🪝

- 🪟 **A new Source picker.** Choose a **Window or screen**, **Browser**, or **Text only** (Clipboard or WebSocket). A window's card then has a **Text** select for how its text is read: **OCR**, **Hook** (straight from the game), **Clipboard** or **WebSocket**, remembered per window.
- 🧩 **Hook now speaks Agent scripts.** With **Hook**, one select picks where the text comes from: the game's **Agent script**, **Automatic**, or a particular thread, each with a preview of its latest line. Many games LunaHook can't reach, emulated console games above all (Switch, PSP, PS2, PS Vita, 3DS and more) and some PC games, have a script in the community's Agent collection that knows exactly where their text is; when yours does, it's at the top of that select (a one-time ~30 MB download), with LunaHook as the fallback. Works on Windows (x64 and ARM64), on Linux for Wine/Proton games and native x64 emulators, and on Mac for Wine games, native Apple Silicon emulators and native Mac games such as Higurashi (via **Launch through Kimochi…** in Settings → Text Hooker).
- 📝 **Your own Agent scripts.** Drop a script into your scripts folder and Hook uses it whenever that game is hooked (matched by executable, Steam app id, window title or emulator title id). Turn on **Custom scripts** in Settings → Text Hooker (they run code inside the game, so they're off until you confirm); the folder includes an example for Unity games. The `kimochi scripts` command checks, installs, enables and reloads scripts, so an AI agent that writes one can put it to use. See [Your own Agent scripts](https://docs.kimochiapp.com/reading/custom-agent-scripts/).
- 🔀 **Hooked text and OCR together.** With Hook, Clipboard or WebSocket over a game, **OCR other text** (on by default) also reads menus, names and choices so you can look them up on the overlay; **Show in log** sends them to the Log too. With Auto align off, the OCR box matching the line shows the exact text.
- 📸 **Quick Shot is always at hand.** It has its own button under the source and its own shortcut (`Shift+F7`, `⌘⇧9` on Mac), and what it reads goes into your open session whatever the source.
- 🎛️ **Overlay options in the sidebar.** While the overlay is on, **Overlay options** gives you Auto align, the overlay style, text regions, Click through to game and Look up on hover without opening Settings.

### Linux 🐧

- 📦 **A Flatpak.** Each release now includes `Kimochi_<version>_x86_64.flatpak` (and `_aarch64`) beside the AppImage and `.deb`; `flatpak install --user` it and open Kimochi from your launcher. It does what the AppImage does (capture, OCR, shortcuts, tray, Wine/Proton hooking, Add to Steam, Gaming Mode) and updates itself the same way. On GNOME it sets up Kimochi's extension; on Hyprland it has the overlay, pop-ups and Quick Shot; on KDE Plasma you pick the game in KDE's share dialog. If a desktop keeps the overlay from the Flatpak, Kimochi says so and points you to the AppImage.
- **Look up on hover on Wayland.** Settings → Overlay and Settings → Shortcuts & Controls now offer **Look up on hover** on KDE Plasma, GNOME (with Kimochi's extension) and Hyprland: rest the pointer on a word to look it up while clicks still pass through to the game. Where there's no Shift feed (niri, some KDE setups), it's shown locked on. (Thanks to maxh for the request!)
- **Fixes:** Quick Shot works again while a game window is your source (no more "The shared screen changed while editing"), and through KDE's share dialog it reads the game, not Kimochi. The speaker button in Yomitan pop-ups plays the word again. Window edges resize properly, notably on KDE Plasma (thanks to acrylic!). On KDE, a minimized game links as your source. Settings → Shortcuts warns when no shortcut could be bound. On Hyprland, Kimochi removes its shortcuts however it quits, so Shift is no longer left captured. Wine games show up in the source picker on WSLg.

### Mac 🍎

- 🍷 **Text hooking for Windows games under Wine.** Kimochi finds them and hooks them in their own Wine prefix with LunaHook, Textractor or an Agent script.
- 🔊 **Sentence audio records just the game.** With a game window selected, only that game's sound is recorded (Wine games included); a display still records all system audio.
- **Fixes:** Choosing a game's window no longer crashes Kimochi on some Macs, and the debug zip from Settings → About now includes the last three crash reports from the past 30 days (no personal details) so crashes can be tracked down from one bug report.

### Also new

- ✨ **A new What's new.** After an update, Kimochi now opens a short tour of the release's highlights, with pictures and short looping videos. Open it again any time from Settings → About → Updates, where **Changelog** has the full list of changes.

### Other fixes

- **Dictionary pop-ups:** On Windows, text in Yomitan, OwOtan, Hachidori and 10ten pop-ups can be selected again (so Anki's `{popup-selection-text}` gets it), and selections in Hachidori and 10ten pop-ups in the Log are visibly highlighted again.

## [1.3.0] - 2026-12-05

### Stats 📊

- **Day view & custom date ranges.** Pick **Day** in the Stats tab for a single day's per-game breakdown (step through days with the arrows or click any square on the calendar), or choose any custom span with the calendar button. Figures now cover just the selected range (including **read** and **new** kanji), the calendar stays crisp at every window size, and the **⋯** menu exports the view as CSV or your full history. (Thanks to pj for the Day view idea!)
- **Settings → Stats, CLI & local stats API.** Reading-time settings now live on their own **Settings → Stats** page alongside an opt-in local HTTP stats API for external trackers and scripts (see the [stats API reference](https://docs.kimochiapp.com/reference/stats-api/)). You can also check stats or log offline reading from the terminal with `kimochi stats` and `kimochi stats add`. (Thanks to bee for requesting the API!)

### Dictionaries 📚

- ✨ **Experimental: OwOtan dictionary engine (Windows & macOS).** AuroraWright's Yomitan fork stores dictionaries with Hoshidicts for much faster imports and smaller storage, with Yomitan's pop-up and Anki mining. Choose it in **Settings → Dictionary** (keeps its own dictionaries separate from Yomitan; not yet available on Linux). (Thanks to 7.ほし for suggesting it!)
- **Yomitan 26.11.25.0 & richer Yomitan API pop-ups.** Built-in Yomitan is updated to 26.11.25.0 (one-time ~15 MB download; keeps your dictionaries and settings), with extended-character highlight fixes and Kazakh/Lao improvements. The Yomitan API pop-up now displays dictionary images and icons, honours your dictionary aliases, collapsible definitions, and display preferences (font, compact layout/tags, pitch accent), and shows dictionary details on badge hover.
- **Cleaner Yomitan API pop-up placement & nesting.** Pop-ups now open neatly below the hovered word (flipping above or shrinking to fit near screen edges), keep parent pop-ups steady across nested lookups, close child pop-ups when clicking a parent, and unwind one level per **Escape** press.
- **Hachidori fixes.** Recover from a blocked or Windows-reserved local port with **Move to a new port** in Settings → Dictionary, fix dictionary images when adding cards to Manatan SRS (thanks to Psylia!), and stop Hachidori getting stuck on "Starting…" mid-session.

### Performance ⚡

- **Faster lookups, smoother overlay & lower memory.** Multi-dictionary pop-ups open and scroll sooner, moving across text stutters less, unused pop-up windows no longer start at launch, and Screen AI now takes frames directly in greyscale — biggest wins on Steam Deck and low-power machines. (Thanks to AuroraWright and bee for the Screen AI tip!)

### Steam Deck & Controllers 🎮

- **Read along & Text Hooker in Gaming Mode.** Read along now opens over hooked text without needing an OCR scan first, outlines and reaches every word across wrapped rows, lets Auto align keep adjusting while Read along is open, and keeps Steam from stealing controller input on SteamOS 3.8.
- **Smoother Gaming Mode UI & sessions.** Touch-friendly in-window drop-downs (thanks to dametime!), automatic Steam on-screen keyboard when tapping text fields, a separate Log session per game with **Screen** capture (thanks to aka!), and more reliable controller menu and back-grip (L4–R5) shortcuts.
- **Pause & scan / Pause & read along.** One **Back** press now closes the reading and resumes the game (thanks to Emp!), both work with the Text Hooker, and pressing a shortcut that can't run now shows a short note explaining why.

### Text Hooker 🪝

- **Tighter Auto align across tricky lines.** Improved character-by-character spacing along long lines (including with MeikiOCR), around narrow dashes, wide digits, full-width spaces, and `！？` (thanks to Ice!), and for mid-row or wrapped sentences in NVL games like Mahoyo (thanks to aka!).
- **Cleaner hooked lines.** Fixed dropped words after long kanji runs with furigana (thanks to レン!), stripped `<r…>` ruby tags (Mahoyo) and stray control codes / hidden English (Muv-Luv), and stopped punctuation-only lines like `「………」` from switching the hook to the speaker's nameplate.

### Linux 🐧

- **Yomitan API pop-ups on Wayland.** Pop-ups now appear reliably under the word on GNOME, KDE Plasma, Hyprland, and niri (in both the overlay and a moved Log window), stay open when you move the pointer onto the card, and play word audio through native PulseAudio/PipeWire without freezing nested pop-ups.
- **Wayland, GNOME, AppImage & Nix fixes.** Fixed crop-area tooltip flicker on KDE/Hyprland, updated GNOME Shell extensions installed by Kimochi 0.2–0.9 automatically (log out and back in once), fixed AppImage save dialogs hitting a read-only path (now opens in Downloads — thanks to Psylia!), and restored `nix run` / `nix build`.

### Other fixes and improvements

- **Overlay:** A closed Yomitan pop-up (with shadow DOM off) no longer leaves an invisible click dead zone (thanks to Ice!), and Auto OCR re-reads lines that differ only in punctuation.
- **Shortcuts:** Changing one shortcut in Settings → Shortcuts & Controls no longer undoes another.
- **Sentence audio:** Replaying a voice line no longer stops Kimochi from attaching game voices.
- **Windows:** Clicking a minimised Kimochi in the taskbar now restores it on the first click.
- **CLI:** `kimochi settings set` applies dictionary engine changes to every open window right away, and `kimochi overlay show` / `overlay text show` turn on the overlay switch so scanned text actually draws.

## [1.2.0] - 2026-11-25

### Game Pausing

- ⏸️ **Pause game on demand.** You can now directly toggle pausing your game or use the new **Pause & scan** and **Pause & read along** in one press. Bind these new shortcuts them in Settings → Shortcuts & Controls in the radial menu section — this works even with Auto Game Pausing off.
- **Windows:** pausing and resuming multi-process games is now much faster.

### OCR & overlay 👓

- 🖱️ **Windows: Keep the mouse cursor visible in games** (opt-in, Settings → Overlay). This setting tries to show the pointer while you move it in games that otherwuse would hide it.
- **Radial menu labels** now sit beneath the ring so longer action names stay readable.
- **Read along bar stays off your text.** Sits outside windowed games, shifts away from the current line in full-screen, and can be hidden or customised in Settings → Overlay → **Read along bar**.
- **Window sources skip the title bar.** New window sources start cropped to their content area on Windows and macOS (needs Accessibility permission), leaving borderless games and manual crops untouched.
- **Hyphenated words across line breaks** in Latin-alphabet languages (`esta-` / `ba`) are read and looked up whole across the overlay, Log, Read along, Anki and Text Hooker.
- **Steadier overlay on busy screens:** unchanged lines stop blinking when Auto OCR catches an icon, and nearby headings stop repeating in the Log.

### Log 📖

- ☑️ **Select several lines at once.** Right-click a line (or open its **⋯** menu) and choose **Select** to pick multiple lines and notes (click or Shift+click), then **Copy text** or **Delete** them together.
- **Keeps up with new lines again** when you're at or near the bottom (even at the line limit or when lines grow), while holding your place when scrolled up or selecting.
- **Lines arrive together and in order:** Auto OCR sends all passages from a screen at once, and bursts of hooked lines stay in order without dropping the newest line.

### Text Hooker 🪝

- 📋 **Copy hooked lines to the clipboard.** Turn on **Copy hooked lines to clipboard** in Settings → Sources → Output to send filtered, deduplicated lines to external tools and browser texthooker pages.
- **Indented lines line up with the game** in Auto align and Transparent mode, without small labels above the text box or short lines shifting the card.

### Linux 🐧

- **Global shortcuts on Niri.** Kimochi writes shortcuts to `~/.config/niri/kimochi.kdl` and can add the include to your Niri config from Settings → Shortcuts & Controls.
- **Niri 26.04 capture:** window, display and Quick Shot capture work with GPU-only screencasts instead of failing with "That source is gone". Thanks to TAG for finding the cause and writing the first fix!
- **Hyprland 0.57:** global shortcuts and the lookup key work again, without overlay words swallowing game clicks.
- **Older Wine (Wine 8):** text and audio hooking work on older prefixes (including older Flathub Wine on Steam Deck), explain how to update when Wine is too old, and stop reporting audio hooking active when blocked by Flatpak.

### Other fixes and improvements

- **Manatan SRS:** sentence audio and screenshots work on mined cards, and Settings → Anki's **Detect** recognises Manatan's note type.
- **Lookup key list:** pick any supported key or mouse button from the new **▾** menu next to **Lookup key** in Settings → Shortcuts & Controls.
- **OCR lookalike letters:** Latin-alphabet words where Screen AI misread a letter as an identical Cyrillic or Greek character can be looked up again.
- **Windows:** Anki crop area saves at 125%, 150% and 175% display scale, and logs an error if saving fails.
- **Controller:** R1 and L1 in the dictionary pop-up move one entry per press instead of three.
- **Settings → Account:** shows when Kimochi Cloud has ended or a payment failed, with a link to manage it.
- **Settings → Text Hooker:** the card preview's game dialogue box now surrounds the card properly.
- **CLI:** `kimochi settings set` with a dotted key (such as `overlayStyle.appearance`) updates open windows right away.

## [1.1.0] - 2026-11-18

### Added

- 📊 **Stats and reading history.** A new Stats tab shows a heatmap with streaks, characters and time per day, reading speed, when you read, per-session totals and your most-read kanji. All your lines are retained and can be exported from the Log's **⋯** menu for apps like exSTATic, or as CSV/JSON. More options are in **Settings → Log**.
- 🎮 **Make the radial menu your own.** Add, remove and reorder its actions, give any action its own keyboard shortcut or controller button, and pick its colours and opacity (Settings → Overlay → Radial menu).
- ⏸️ **Auto Game Pausing** (opt-in, Settings → Overlay) freezes the game while you look up a word, use the radial menu or draw a region. This is experimental and might not work on every game!
- ✨ **Transparent/invisible overlay mode:** Hover cards and the Text Hooker card can now be **Transparent**, for those who prefer seeing the game's own text while doing lookups. A faint outline marks the word being looked up. You can choose this look for the OCR overlay's cards and the Text Hooker card independently.
- **Dictionary opacity:** Fade the dictionary pop-up so your game shows through it, with any dictionary (Settings → Dictionary or Settings → Overlay).
- 🖱️ **Look up with a mouse button.** The lookup key can now be the middle, back or forward mouse button.
- **Look up on hover:** On a similar note, you can now look up words just by hovering over them, with no key or mouse button needed (Settings → Overlay).
- **Hachidori for other languages,** with its own dictionaries and settings for each language it reads. (Experimental)
- **🎮 PlayStation button names** (✕ ○ □ △, L1/R1…) for DualSense and DualShock pads, and a clearer, consistent look for every shortcut button in Settings.
- **Windows: Restart as administrator** for games that run elevated (Genshin Impact, among others), so the lookup key works over them.
- **Mac: Kimochi offers to move itself to Applications** when opened from Downloads or the disk image.
- **Linux: Niri window capture,** and text hooking for NixOS Steam's private Wine sessions.

### Changed

- **Hooked lines show up sooner.** The Text Hooker's **Line delay** is now 100 ms (was 300 ms), with a new 50 ms option, and changes apply straight away.
- **Text hooking is much smarter about which text to follow.** It stays on the right hook through a whole game, checks the screen before switching, and handles many more engines cleanly: Ren'Py lines come straight from Ren'Py; Unity games that draw text character by character or keep earlier lines on screen get one clean line per sentence, on time; multilingual games (Yuzusoft and others) keep only your language; RPG Maker name and colour codes are resolved; and names in 《》 are no longer cut.
- **Cleaner voices from audio hooking.** Voices in Electron and NW.js games (TyranoScript, RPG Maker MV/MZ) now come straight from the game, more voice formats are recognised, leading silence is trimmed, and with the speech model downloaded Kimochi matches each line to the clip that says its words, even when the text arrives late.
- **The Text Hooker card sits right on the game's text.** With Auto align, it's placed glyph by glyph, with no drift along long lines and no twitching between them. When it's not over the game window it now takes regular clicks.
- **A tidier Text Hooker settings page,** with a column of your games (named after their window title), per-game **Show card**, and each game's reading stats.
- **Downloads come from Kimochi's own server first** (downloads.kimochiapp.com), with GitHub as the fallback, and dictionary downloads carry on in the background while you use the app.
- **Dictionary engines updated:** Hachidori 0.5.2 (older and literary conjugations), Yomitan 26.11.2.0, and 10ten 1.29.0 (read words aloud).
- **Controllers on Windows:** Xbox-style pads are read with XInput automatically.
- **Windows uninstaller** can optionally remove all your settings and data (unticked by default).
- Small polish to Overlay appearance and dropdowns, plus performance and reliability improvements throughout.

### Fixed

- **Windows overlay:** lines up again after a game goes full screen, and its text no longer disappears after Alt+Tab.
- **Read along** outlines the whole word the dictionary matched, including around punctuation, and the built-in Yomitan pop-up follows your light or dark appearance.
- **Steam Deck Gaming Mode:** Set OCR crop works again.
- **Linux:** clearer errors when a Wine game can't be hooked, and hover popups on Niri close when the pointer leaves.

## [1.0.0] - 2026-11-15

### Added

- **⭐ Read in other languages!** Pick the language you're learning in Settings → Language. This is experimental, since Kimochi was built originally for Japanese-only. So feedback is welcome.
- **Add more local accounts.** Add accounts that live only on your computer. Each account can also have its own Yomitan profile, which is helpful if you're learning multiple languages.
- **📝 Edit lines and add notes in the Log.** Press **E** to fix a misread line, or **A** to add a Markdown note (with **@** mentions from your Notebook).
- **Look up on hover** can now work with hover only (no key required) (Settings → Shortcuts & Controls).
- **Text Hooker card:** You can now optionally show it only while you hold the lookup key, and preview and adjust it live in Settings.
- **Turn off saved OCR images and audio clips** by setting their retention to 0 in Settings → Log & Sessions.
- **Windows** can now read controllers with XInput.

### Changed

- **✨ Settings, reorganised.** An updated Account section comes first (all your settings are saved per account), OCR and Overlay are separate pages, and Overlay appearance has a nice live preview.
- ⚡ **Auto OCR is about twice as fast with local engines**, it also adapts to your computer, drops less lines during fast dialogue, and uses less CPU.
- ⚡ **Yomitan API lookups are faster**, even with lots of dictionaries. (Be sure to update the helper in Settings → Dictionary).
- **Quieter activity ticker** at the foot of the Log. You can also hide it entirely.
- **Browser extension:** Some fixes to make it work better on manga sites.

### Fixed

- **Text Hooker:** the overlay card lines up better with the game text, and hooked voice audio matches better. Games run through Flatpak apps on Linux can now be hooked.
- **Lookups:** Some fixes to lookups over line-breaks.
- **Linux:** Misc. fixes for the GNOME extension, and Auto OCR now sees your game on Hyprland 0.57.
- **Gaming Mode on Bazzite and other non-Deck hardware:** the controller menu should stay open.
- **Controllers:** The controller settings show the button presses for the correct controller.
- **Settings:** Fixed issue saving some settings, and prevented crashes with bad settings.
- **Reading time** accuracy improvement; it keeps your whole session after a break.

## [0.9.0] - 2026-11-11

### Added

- 🪟 **Linux: Kimochi's own window picker.** On GNOME, KDE Plasma 6, Hyprland, Sway and COSMIC, Kimochi now lists your windows with live previews, just like on Windows and macOS. No more desktop screen-share dialog and no more 'linking': the overlay follows your game as you move, resize or full-screen it, and **Bring to front** works everywhere.
- 🔍 **New OCR engine: Screen AI.** The on-device OCR from Google Chrome, now in Settings → OCR & Overlay on macOS, Windows and Linux. It's fast, very accurate on game text (horizontal or vertical), and works offline. It's a one-time download of about 80 MB, or none if Chrome already has it.
- 🎴 **New OCR engine: VOCR6.** A tiny (3.6 MB), super-fast offline OCR made for visual-novel dialogue boxes. Great for horizontal dialogue and speaker names; for manga, vertical text or busy screens, use another engine.
- 🐧 **GNOME 47 to 51 are supported** (Ubuntu 24.10+, Fedora 41+), not just GNOME 46.
- 🎮 **Steam Deck in Desktop Mode: look words up with a button.** Hold the L4 back grip and move the pointer over text with the trackpad. You can pick another button in Settings → Shortcuts & Controls.
- A **maximize** button in the title bar of Kimochi's windows.

### Changed

- **GNOME: the welcome guide sets up the GNOME extension** for you, and Kimochi keeps it up to date.
- **Text hooking:** the hooked-text menu no longer jumps around as lines arrive, and only lists text with Japanese in it (the rest is under **Show all**).

### Fixed

- **Hachidori** no longer gets stuck at startup.
- Closing a game/source window now resets the app to **Choose a source**, instead of leaving the broken one there.
- **NixOS:** the AppImage now starts with `appimage-run`.
- Text hooking no longer shows long lines twice in some games.
- **Steam Deck in Desktop Mode:** the controller menu button (R4) and other controller shortcuts now work, whichever window has focus.
- **Linux:** changing the crop area, or clicking the source preview, now brings the game to the front.
- **Linux (Wayland):** **Crop area** works on every monitor, not just the main one.
- **KDE Plasma and Hyprland:**
  - A new crop replaces the old one, and **Clear OCR crop area** works.
  - Whole-screen scans no longer miss text in the top-left corner.
- **Hyprland (Omarchy):**
  - The overlay now follows Proton and Wine games.
  - The Scan and Controller shortcuts work without editing your Hyprland config.
  - Hovering a word on the overlay looks it up again.
  - A game tiled next to Kimochi no longer asks you to link its window.
- Verbose logging records more about controllers, to help debug ones that aren't detected.

## [0.8.1] - 2026-11-10

### Added

- **Audio hooking on Linux/Steam Deck.** Windows games played through Proton or Wine now give you clean voice clips straight from the game, just like on Windows.

### Fixed

- **Windows: no more yellow capture border.** Kimochi now hides the yellow border Windows draws around selected windows.
- **Steam Deck:** Text hooking is showing again, and Audio hooking now works on the Steam Deck, in both Gaming Mode and Desktop Modes. Plus a bunch of other smaller Steam Deck fixes.

## [0.8.0] - 2026-11-10

### Added

- ⭐ **Audio hooking (Windows).** Ok, so this feature is maybe kind of niche, but I think it's cool! Kimochi will now extract clean voice audio where possible directly from the game, instead of just cutting it out of the system audio. This means you get **clean sentence audio without background music or sound effects**, ready to add to Anki cards. This only works on Windows when you're hooking a game, and only when it _can_ be hooked, but engine support for VNs is pretty good.
  - It's on by default when you're hooking, but you can toggle it off in the sidebar UI.
  - If you find a game where this doesn't work and you'd like it to, let me know. 💬
- **Overlay support on KDE Plasma (Wayland).** The overlay should now work on KDE Plasma!
- **Lookup key**: You can now choose the modifier key you have to hold to look up words on the overlay (default is still Shift) in **Settings → Shortcuts & Controls**. Good for visual novels that skip text with Shift.
- **Hachidori sharing relays (experimental).** Hachidori in Kimochi can now link to a shared Hachidori through a relay (the Hachidori Anki add-on's, or `hachidori-relay`). Go to **Settings → Dictionary → Sharing** in Hachidori to set it up.

### Changed

- UI: Text hooking is now a toggle switch under the source selector in the sidebar. You can seamlessly switch between hooking or just plain OCR while playing a game.
- Text hooking has been improved to work with more game engines and auto-selects their dialogue more reliably. This includes Unity, TyranoScript and RPG Maker MV/MZ games. There should also be fewer parsing issues and hangs.
- **Scan after a button press** was moved to **Settings → Shortcuts & Controls**.
- Controller buttons you've set stay visible in Settings even when your controller is disconnected.
- **Verbose logging** (Settings → About) now stays on for a day, even across restarts, and records more detail to help debug issues, especially on Linux and the Steam Deck.

### Fixed

- The Notebook, Anki and Settings views open faster, without a "Loading…" message.
- Fixed Yomitan lookup timeout errors in the Log.
- Yomitan's popup should close properly when you move off it.
- Hachidori's nested popups/lookups now work!
  - Also, text you select in a Hachidori popup now goes into Anki's `{popup-selection-text}` field.
- Made some fixes and improvements to the overlay text placement algorithm.
- AnkiConnect no longer drops out with "error sending request for url".
- Hachidori and 10ten lookups on macOS should remain quick (macOS was lowering their priority).
- Linux (including the Steam Deck): importing large or many Yomitan dictionaries no longer stops with "not enough space" once they pass about 1 GB.
- Steam Deck Gaming Mode: restarting a game no longer loses its crop. Before, **Crop** and scans failed until you chose the game again.

## [0.7.0] - 2026-11-07

### Added

- ⭐ **Browser extension (early preview).** Read Japanese in pictures on web pages, like manga pages or game screenshots. Click Kimochi in the browser toolbar and pick a picture: Kimochi reads it, adds the text to the Log and draws the text over the picture for your browser's dictionary pop-up (Yomitan, 10ten). With **Auto** on, it reads the picture again when it changes. Each site gets its own session. Choose **Browser** as the source, and install the extension from **Settings → Browser Extension** (Chrome, Edge, Brave, etc).
- ⭐ **Kimochi on the command line.** Install the `kimochi` command from **Settings → Command line** to drive Kimochi from a terminal or a script: scan and print the text, follow the Log, add lines, switch sessions, sources and OCR engines, change settings, and stream events as JSON.
- **Magpie support.** The overlay, hover lookups and dictionary pop-ups line up with games scaled by Magpie and correctly stay above them.
- **A fuller session manager** in the Log's **Manage sessions** and in **Settings → Log & Sessions**: each session's reading time and line count, its description and last five lines, and clearing or deleting several at once (Shift-click ticks a run).

### Changed

- **A tidier sidebar.** Just made some nice tidy and polished CSS changes to the sidebar ✨

### Fixed

- **The overlay works on more Linux desktops.** On Wayland desktops such as Hyprland, Sway and KDE Plasma, the installed app no longer says the overlay isn't supported.
- **Text Hooker: improved text processing.** Some engines send each row of the text box on its own, so the card and the Log showed only the last line. This should be fixed now. We also filter out VN script codes better in the output.
- **Smoother hover cards with Click through text to the game on.** With Hachidori, hover cards no longer flicker as they fade in, and text lights up only while you hold Shift.
- **Mini mode's title bar clean up.** That's it. That's the change :)

## [0.6.1] - 2026-11-05

### Added

- **Help button.** The ? in the title bar takes you to the Discord, lets you request a feature, or lets you report a bug from inside Kimochi, with debug data attached so it's easier to fix.

## [0.6.0] - 2026-11-04

### Added

- ⭐ **Text Hooker on Linux and Steam Deck.** Windows games running through Proton or Wine can now be hooked, in Gaming Mode too, just as on Windows. Native Linux games still use OCR.
- **Text Hooker settings in the controller menu.** Choose the dialogue text, and show, move, resize and style the card without leaving the game.
- **Hide the Text Hooker card** with **Show the card over the game** in Settings → Text Hooker. Lines still reach the Log.

### Changed

- **Faster startup.** The main window appears sooner, already in your theme, with your Log ready.
- **Faster dictionary lookups.** Hachidori, 10ten and the Yomitan API pop-ups load quicker.
- **Less CPU and memory.** Auto OCR no longer keeps re-reading a line with a blinking ▼ or cursor, and OCR engines you switch away from are unloaded.
- **Anki crop on the Text Hooker card**, in place of Crop area, to set what your cards' screenshots show.
- **No controller navigation in Kimochi's windows.** Use touch, a mouse or the keyboard; reading over a game with the controller is unchanged.
- **Settings → About** now credits LunaHook and Textractor, with a logo for every project.
- **Steam Deck Gaming Mode**
  - Steam Deck gets an adjusted UI; a new Source tab sets you up in three steps (choose your game, check how it's read, get back to playing). The UI is scaled up for readability.
  - Kimochi uses much less CPU while you play.

### Fixed

- **Sentence audio** no longer goes missing from a line later on.
- **No crash on quit** while Auto OCR is reading the screen.
- **Manga OCR** reads a game's long horizontal lines whole.
- **The controller menu** opens above the Text Hooker card, and its Recent text matches the Log.
- **Windows and Linux**
  - Auto OCR works with Google Lens and Manga OCR again.
- **Linux**
  - Wayland: scanned text shows over the game reliably, and Hachidori and 10ten look words up there.
  - GNOME: the overlay no longer blocks clicks on the desktop, scanning the whole screen no longer reads Kimochi itself, and the crop editor saves the crop you just drew.
  - Hyprland: a shared window shows its app's name and icon, and each game keeps its own crop.
  - The AppImage plays sounds again, Copy debug info works, and Yomitan's pop-up uses Kimochi's fonts.
- **Steam Deck Gaming Mode**
  - Kimochi follows the game you switch to, with that game's own crop.
  - Other misc. fixes and improvements.

## [0.5.0] - 2026-11-03

### Added

- ⭐ **Text Hooker** is now available as a new source option (Windows-only): choose a game in the source menu and Kimochi reads its text from inside the game, with no OCR required. It downloads a text hooker the first time (LunaHook, about 6 MB; or Textractor if LunaHook can't hook the game), picks the dialogue out of the game's text by matching it to what's on screen, and remembers that choice for the game.
  - **Text Hooker overlay**: each hooked line shows in a card over the game as soon as it comes in, always visible, with its words looked up as usual. With **Auto align** on, OCR finds the line on screen in the background and the card sits over the game's own text. Optionally, you can hold Shift and drag the Text Hooker card yourself to a different location.
  - **Settings → Text Hooker**: defaults for every game, and a page for each game you've hooked, with its icon, its name and its Log session. A game can change any default. Games you've hooked are hooked again automatically when they start. Open it from **Manage** beside **Text hooker** in the sidebar, or from the card's ⋯ menu.
- **10ten's pop-up size** in Settings → Dictionary, under 10ten's settings: **Compact** (new default, the size of Yomitan's), **Medium**, or **Large** (10ten's own). Longer entries fade out at the edge; move onto the pop-up to scroll. For bigger or smaller text, use Font size in 10ten's settings.
- A **hint bar** under the text you're reading says what Shift does. It sits just below the crop area (or the game's window), or at the bottom of the screen for a full-screen game. Close it with its ×; Settings → General → Overlay hints brings it back.

### Changed

- **Clicks go through the overlay's text to the game.** Text boxes over a game's buttons no longer get in the way: without Shift, clicking on them clicks the game. Hold **Shift** to light text up, look words up, click a word, or drag and use the Text Hooker card; once lit, text stays clickable while your pointer is on it, even after you let go of Shift. With a dictionary pop-up open, your next click outside it just closes it and doesn't reach the game. A pop-up you're in, and the card's ⋯ menu once it's open, stay clickable without Shift. Prefer the old way? Turn off **Click through text to the game** in Settings → OCR & Overlay. (Linux Wayland keeps the old behaviour, since Kimochi can't see Shift there.)
- **Kimochi no longer switches to mini mode on its own** when the game goes full screen. Instead, if the game goes full screen on the same screen as Kimochi, Kimochi stays its size and is kept on top of the game until the game leaves full screen; unpin it to stop that. On another screen, nothing changes. To get mini mode back, turn on **Switch to mini mode** in Settings → General → Full-screen games; it now only happens when the game is on Kimochi's screen.

## [0.4.0] - 2026-11-03

### Added

- **Exclude overlay from screen recording** in Settings → OCR & Overlay. This is on by default, but if you want to be able to screenshot the overlay and other parts of Kimochi, you can turn it off.

### Changed

- **Auto OCR is much quicker**, especially with a local engine on a machine without a fancy GPU.
- **Japanese only** filtering has been tweaked and renamed to **Drop lines**: by default the Log and the overlay skip lines with no Japanese in them. Choose **Mostly not Japanese** to also skip lines that are mostly something else, with only a kana or two, or **Off** to keep everything. It's in Settings → Log & Sessions and Settings → OCR & Overlay (the same setting in both).
- 10ten now waits for <kbd>Shift</kbd> before looking a word up, like Yomitan and Hachidori, instead of opening its pop-up whenever the pointer crosses a word.

### Fixed

- On Windows, Auto OCR now works properly with OneOCR as the engine.
- With the overlay's grouped mode on, a card's sentence is the whole bubble again rather than only the line you looked the word up on, and a word that wraps onto the next line can now be looked up.
- On Windows, fixed an issue that was showing a blank white box on the screen.
- Hovering the source card no longer covers it with a picture of the source window when that window sits behind Kimochi.
- On Windows, holding your lookup key (Shift) while moving onto a word in the overlay opens the dictionary again.
- **Windows:** Fix some issues with screen DPI and scaling when rendering quick shot and the overlays, as well as issues with pen/tablet devices.
- With **Verbose logging** on (Settings → About), Kimochi now also records how the mouse, pens and touch reach its windows, to help track down pointer problems.
- Cards added from a dictionary popup get enhanced with a screenshot again when the dictionary saved only part of the line as the sentence.
- On macOS, clicking a source now brings its window to the front properly.

## [0.3.0] - 2026-10-31

### Added

- **New offline OCR engine, PaddleOCR:** This model is a fast, accurate local engine for game text (PaddleOCR's PP-OCRv6 model). It uses your GPU card where it can, and its model (about 30 MB) downloads separately the first time you choose it in Settings → OCR & Overlay. Shout out to _Nadekai_ in Discord for the suggestion and early benchmarking. 💥
- **Quick Shot:** pressing its shortcut again now closes it if you haven't drawn a box yet, or scans the box you've drawn, the same as Esc and Enter. 🎯
- **Mouse buttons as shortcuts:** on Windows, the scan and controller-menu shortcuts can now be the **middle**, **back** or **forward** mouse button.

### Changed

- **Smarter Auto OCR:** with a local engine selected, that engine now watches the screen for new text itself, so lines no longer flicker out of the overlay when a different engine misreads them. With an online engine or Manga OCR, Auto OCR watches with the best engine already on your computer. You can choose the watching engine under Auto OCR's advanced options. ⏩
- **Faster local OCR on Linux:** MeikiOCR scans on the CPU take about half as long, and use less CPU. ⚡
- **A new look for the overlay.** Scanned text is marked with a soft tinted box instead of an underline, and hovering a word turns it into a floating card in the style of Kimochi's own windows, with a little room around the text and a lighter weight. With the "Group text into regions" setting on, nearby lines share one box that works the same way.
  - **Settings → OCR & Overlay → Overlay look:** choose the highlight colour and how strongly it shows, and whether the cards are light, dark or the same as Kimochi, with live previews of each. A fourth choice, **Blend**, fills each hovered card with the colours behind that word on your screen to blend in with the source. 🎨

### Fixed

- After switching dictionaries, the sidebar and Settings could keep showing "Starting Yomitan…" even though Yomitan was already working.
- With "Group text into regions" on, text read by Apple Live Text or Google Lens now merges correctly into one region per dialogue box.

## [0.2.2] - 2026-10-29

### Changed

- **New default shortcuts on Windows and Linux:** **Shift+F8** to scan and **Shift+F9** for the controller menu. The old Ctrl shortcuts made many visual novels skip text. Shortcuts you've changed yourself are kept, and macOS is unchanged.
- Shortcuts can now also use **Insert** (alone or with Shift), and on Windows and Linux **Pause** or **Scroll Lock**.
- **Far less CPU use on Windows while a game is running:** Kimochi now reads the game's frames only when it scans, instead of all the time.

### Fixed

- **Windows:** looking up a word no longer steals the game's focus, the Log's dictionary pop-up accepts clicks, tapping Alt no longer freezes Kimochi's windows, Quick Shot's Escape and Enter work while the game is focused, screen recorders can capture the overlay and dictionary when a game window is the source, and quitting really quits instead of lingering in the background.
- **Steam Deck and Gaming Mode:** read-along with a controller is faster and more reliable, the free cursor works in the full-screen dictionary, Hachidori finds common words again on Linux, and Steam's interface no longer crashes when read-along is left open.
- **OCR:** Auto OCR keeps going when the game minimises or the text reader falls behind, the overlay adjusts at once to resolution and scaling changes, and with a whole display as the source Kimochi no longer reads its own windows.
- **Memory and settings:** the Welcome guide frees its memory when closed.

## [0.2.1] - 2026-10-28

### Added

- **Much faster Manga OCR.** This model will now run faster with a compatible GPU, and it's even improved when it falls back to CPU only.
- **Debug info for bug reports.** Settings → About → Debug info has a **Copy** button that puts a report on your clipboard. **Save debug bundle** saves the same report with recent logs as a zip. **Verbose logging** records extra detail while you reproduce a problem.

### Changed

- Kimochi uses far less CPU on the Steam Deck and other Linux PCs.
- "Built-in Yomitan" is renamed to just **Yomitan** ("Runs inside Kimochi").
- Clearer OCR engine descriptions in the welcome guide and Settings

### Fixed

- MeikiOCR on Windows should recognize text correctly again
- Steam Deck: Fixed a whole bunch of compatibility and performance issues with Steam Deck.
- Sentence audio recording works on Linux AppImages, including Steam Deck, instead of stopping with a PipeWire error.
- Kimochi's own windows can be screenshotted and screen-recorded again (Snipping Tool, ShareX and so on). Only the OCR overlay and dictionary pop-ups stay hidden from captures.
- The welcome guide no longer loses Jitendex's download and import progress when you switch windows or steps.
- Switching dictionary engine while Jitendex is importing waits for the import to finish instead of interrupting it.
- Yomitan settings no longer get stuck loading on some Windows machines; if startup does stall, a Retry button appears.

## [0.2.0] - 2026-10-27

- First alpha release of Kimochi.
