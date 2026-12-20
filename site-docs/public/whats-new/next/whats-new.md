---
title: What's new in Kimochi 1.5
summary: Sharper Anki cards with auto-cropped bars, game-only sentence audio on every OS, unified shortcuts, and Linux Flatpak parity.
---

## Cleaner, sharper Anki cards
tag: Card Mining
image: anki-cards.webp
alt: Settings → Anki → Card enhancement showing Crop black bars, the Screenshot quality slider set to High, and Bold the word.
link: https://docs.kimochiapp.com/lookups/anki/

Card screenshots are now sharper by default, with a **Screenshot quality** slider from **Low** to **Highest** and automatic **Crop black bars** for letterboxed, 4:3 and 3DS games. Cards added from the Yomitan API pop-up also **bold the word** you looked up right in the sentence, as it appears there.

## Game-only sentence audio, everywhere
tag: Sentence Audio
image: game-audio.webp
alt: Line art showing a game's audio waveform flowing directly into an Anki card while background music and voice chat are kept out, across Windows, Linux and Mac.
link: https://docs.kimochiapp.com/lookups/anki/

With a game window selected, sentence audio now records **just the game** on **Linux** and **Windows** too—joining Mac—so your music, calls and other apps stay out of your Anki cards. The first line after launch gets its audio, and new games lock onto their own voice clips in seconds instead of waiting on background music.

## Every shortcut & controller in one place
tag: Shortcuts & Controls
image: shortcuts-controls.webp
alt: Settings → Shortcuts & Controls listing every command grouped under Scan, Read, Pause and Open with both keyboard shortcuts and controller buttons.
link: https://docs.kimochiapp.com/reference/shortcuts/

**Shortcuts & Controls** now lists every command together (**Scan**, **Read**, **Pause**, **Open**) with both keys and controller buttons, and shares its bindings with the 8-slot radial menu (which now welcomes **Quick Shot**). Steam Deck Gaming Mode reads external Bluetooth and USB controllers, opens hooked lines with **Scan & read along**, and keeps Read along and the radial menu open in the Flatpak; Windows reads the **DualSense** directly even alongside Steam.

## Linux & Flatpak come of age
tag: Linux
image: linux-flatpak.webp
alt: Line art of the Flatpak cube connected to Linux desktop, text hooking, audio and overlay icons.
platforms: linux
link: https://docs.kimochiapp.com/install/linux/

The **Flatpak** now matches the AppImage: text hooking (including Wine desktops and Box64/FEX), game voice clips, direct window listing and capture on **KDE Plasma** without the share dialog, and instant restarts after updating. Plus **Hachidori** pronunciations (system speech and AppImage Ogg audio) and AVIF dictionary images, and steadier overlays and pop-ups on **GNOME**, **Hyprland**, **Niri** and **X11**.

## Also in this release
kind: more
headline: Thank you for learning with **Kimochi**

- **Performance:** Faster startup, lower idle overhead, streamed capture frames and snappier dictionary lookups across every OCR engine.
- **Auto OCR:** Stays on when you close or switch sources, and stops flickering or re-reading around blinking "next" arrows.
- **Text Hooker:** Hook games shown through **gamescope** (automatic, including Proton on Steam Deck) or **ShaderGlass** via **Custom hook process**, automatic hook selection works out of the box with Google Lens, ARM Linux (Box64/FEX) and Wine desktops are supported, and LunaHook 12.1.4.9 fixes CatSystem2 furigana.
- **Mac:** The overlay and pop-up now show over full-screen **CrossOver** and Wine games, display scans read the app on screen, displays keep consistent numbers (`Display 2` for an iPad), and Parallels Retina captures and dictionary icons are fixed.
- **Overlay & Pop-ups:** Selected word outlines match your highlight colour, closing a pop-up clears the word highlight, and 10ten stays open until you click away.
