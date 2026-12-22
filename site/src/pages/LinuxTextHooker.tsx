import { Link } from 'react-router'
import { Prose } from '../components/Prose'
import { FaqAnswer } from '../components/FaqAnswer'
import { LINUX_HOOKER_FAQ } from '../content/linuxHooker.js'
import { LINUX_HOOKER_PATH } from '../lib/seo.js'
import { docsUrl } from '../lib/docs.js'

/**
 * /linux-steam-deck-text-hooker: text hooking Windows games through Proton or Wine, written for
 * people searching for a Textractor alternative on Linux or a hooker for the Steam Deck. Every
 * claim here must match https://docs.kimochiapp.com/reading/text-hooker/ (or a released
 * CHANGELOG entry); the FAQ at the bottom is also the page's FAQPage JSON-LD.
 */
export function LinuxTextHooker() {
  return (
    <Prose
      title="Text hooking on Linux and Steam Deck"
      lede="Textractor and LunaTranslator are Windows-only programs, so on Linux you normally have to run them inside the game’s own Wine or Proton prefix yourself. Kimochi runs them for you. 💪"
      page={LINUX_HOOKER_PATH}
    >
      <p>
        Kimochi is a free, open-source app for reading games in Japanese (and other languages!). Text hooking means
        using another program to read a game&rsquo;s text from inside the game instead of off the screen.{' '}
        <Link to="/download/linux">Install Kimochi on Linux or Steam Deck</Link>.
      </p>

      <h2 id="how-it-works">How it works</h2>
      <ul>
        <li>
          Kimochi runs LunaHook with the game&rsquo;s own Proton or Wine, inside the game&rsquo;s prefix. Neither hooker
          comes with Kimochi: the first time you hook a game, it downloads LunaHook (about 6&nbsp;MB). For games
          LunaHook can&rsquo;t reach — emulated console games (Switch, PSP, PS2, PS Vita, 3DS and more) and some PC
          games — Kimochi also supports the community&rsquo;s <strong>Agent scripts</strong> (a one-time ~30&nbsp;MB
          download) as well as <a href={docsUrl('/reading/custom-agent-scripts/')}>your own custom Agent scripts</a>.
        </li>
        <li>
          It hooks Windows games run through Steam (Proton) or a Wine launcher such as Lutris, Bottles or Heroic,
          including <strong>Wine desktops</strong> (<code>explorer /desktop=…</code>), games run through Flatpak apps,
          games on <strong>ARM64 Linux</strong> running in Wine under <strong>Box64</strong> or <strong>FEX</strong>,
          and games in NixOS Steam&rsquo;s own Wine sessions (that needs <code>nsenter</code> from util-linux).
          Kimochi&rsquo;s <strong>Flatpak</strong> hooks games just like the AppImage.
        </li>
        <li>
          Games upscaled with <strong>gamescope</strong> (including Proton games on Steam Deck) are found and hooked
          automatically. For games shown through another wrapper window (such as <strong>ShaderGlass</strong>), choose{' '}
          <strong>Hook</strong> in the source&rsquo;s Text menu to pick the game&rsquo;s process directly.
        </li>
        <li>
          A hooked game sends several streams of text, called threads: the dialogue, the speaker&rsquo;s name, menus.
          The first time, Kimochi picks the dialogue by reading the game&rsquo;s window with your OCR engine (including
          Google Lens out of the box, with no local model download required) and matching each thread against
          what&rsquo;s on screen. Pick another thread if it got it wrong; your choice is remembered for the game.
        </li>
        <li>
          Each line lands in the Log and, with the overlay on, in a card over the game&rsquo;s own text, where you can
          look its words up — while <strong>OCR other text</strong> (on by default) still reads menus, names and HUD
          elements around the dialogue.
        </li>
      </ul>
      <p>
        Start the game, choose its window in Kimochi&rsquo;s sidebar, and set <strong>Text</strong> to{' '}
        <strong>Hook</strong> at the bottom of its card. Kimochi remembers the choice for each window, so next time it
        hooks straight away. The full guide is <a href={docsUrl('/reading/text-hooker/')}>Text hooking in the docs</a>.
      </p>

      <h2 id="steam-deck">On the Steam Deck, in Gaming Mode</h2>
      <ol>
        <li>
          Install Kimochi once from Desktop Mode (<Link to="/download/linux#steam-deck">Steam Deck install</Link>, or{' '}
          <a href={docsUrl('/install/steam-deck/')}>step by step in the docs</a>
          ), and let it add itself to your Steam library.
        </li>
        <li>
          In Gaming Mode, start Kimochi from your library, then your game. Choose the game in Kimochi&rsquo;s{' '}
          <strong>Source</strong> tab.
        </li>
        <li>
          Back in the game, press <strong>R4</strong> (the upper right back button) for Kimochi&rsquo;s controller menu
          — external Bluetooth and USB controllers work too, such as when docked to a TV. While you&rsquo;re hooking a
          game, <strong>Read along</strong> (or <strong>Scan &amp; read along</strong>) opens the current hooked line
          directly: step through its words with the D-pad, and each one&rsquo;s dictionary entry opens. Its{' '}
          <strong>Text Hooker</strong> item has the card&rsquo;s settings.
        </li>
      </ol>
      <p>
        See <a href={docsUrl('/controller/gaming-mode/')}>Gaming Mode</a> in the docs.
      </p>

      <h2 id="audio-hooking">Sentence audio from the game itself (Audio hooking)</h2>
      <p>
        For hooked Windows games, <strong>Audio hooking</strong> (on by default in{' '}
        <strong>Settings → Anki → Card enhancement</strong>) takes each line&rsquo;s voice straight from the game for
        its <a href={docsUrl('/lookups/anki/#sentence-audio')}>Anki sentence audio</a>, without the music or sound
        effects. When a line&rsquo;s voice can&rsquo;t be taken from the game, Kimochi records only that game
        window&rsquo;s audio (including Wine desktops under Box64 or FEX) so your music and calls stay out of your
        cards, falling back to all system audio only when capturing a whole screen or when the game&rsquo;s sound
        can&rsquo;t be isolated.
      </p>

      <h2 id="limits">What can&rsquo;t be hooked</h2>
      <p>
        LunaHook and Textractor hook Windows games (and community or custom Agent scripts also reach many emulated
        console and PC games). These can&rsquo;t be hooked:
      </p>
      <ul>
        <li>
          <strong>Native Linux games without an Agent script.</strong> If a game also has a Windows version on Steam,
          you can run that instead: the game&rsquo;s{' '}
          <strong>Properties → Compatibility → Force the use of a specific Steam Play compatibility tool</strong>.
        </li>
        <li>
          <strong>Games built for ARM64</strong> (a Windows game must be a 32- or 64-bit x86 program — x86/x64 Windows
          games running in Wine under Box64 or FEX on ARM64 Linux do work), and apps that are protected or running as
          administrator.
        </li>
      </ul>
      <p>
        For those, read the game <a href={docsUrl('/reading/sources/')}>with OCR</a>, or feed Kimochi from a texthooker
        you run yourself, over WebSocket or the clipboard (either over the game&rsquo;s window with the full overlay
        card, or as Text only).
      </p>

      <h2 id="other-hookers">Already use Textractor, LunaTranslator or Agent?</h2>
      <p>
        Kimochi stands on their shoulders. Its hooker is LunaHook, from{' '}
        <a href="https://github.com/HIllya51/LunaTranslator">LunaTranslator</a>, and{' '}
        <a href="https://github.com/Artikash/Textractor">Textractor</a> is its fallback. What Kimochi adds is running
        them in the right prefix for you, picking the dialogue, and putting the lines over the game.
      </p>
      <p>
        If you&rsquo;d rather keep your own hooker, such as Textractor, LunaTranslator or{' '}
        <a href="https://github.com/0xDC00/agent">Agent</a>, point Kimochi at it over WebSocket (any texthooker that
        sends its text over a WebSocket works), or have it copy each line to the clipboard. See{' '}
        <a href={docsUrl('/reading/texthookers/')}>Texthookers and clipboard</a>. And if you want a different workflow
        altogether, <a href="https://github.com/bpwhelan/GameSentenceMiner">GameSentenceMiner</a> has its own text
        hooking and advanced Anki card enrichment; the <Link to="/compare">comparison</Link> has more.
      </p>

      <h2 id="faq">Questions</h2>
      {LINUX_HOOKER_FAQ.map((item) => (
        <section key={item.id} id={item.id} aria-labelledby={`${item.id}-q`}>
          <h3 id={`${item.id}-q`}>{item.q}</h3>
          <FaqAnswer item={item} />
        </section>
      ))}
      <p>
        More answers about Kimochi in the <Link to="/faq">FAQ</Link>.
      </p>

      <p className="text-small">
        Textractor, LunaTranslator, LunaHook, Agent and GameSentenceMiner belong to their own authors and aren&rsquo;t
        affiliated with Kimochi.
      </p>
    </Prose>
  )
}
