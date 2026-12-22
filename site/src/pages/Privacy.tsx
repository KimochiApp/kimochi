import { Link } from 'react-router'
import { Prose } from '../components/Prose'

const ISSUES = 'https://github.com/hamstu/kimochi/issues'

export function Privacy() {
  return (
    <Prose
      title="Privacy"
      lede="Kimochi has no analytics, and accounts are optional. This page lists exactly what leaves your computer, and when."
      page="/privacy"
    >
      <h2 id="summary">The short version</h2>
      <ul>
        <li>
          A Kimochi account is optional. The app works fully without one. If you create one, we store what is listed
          under <a href="#accounts">Accounts</a>, and deleting the account removes it.
        </li>
        <li>The app has no analytics, telemetry, crash reporting or advertising.</li>
        <li>
          Your captures, log, notebook, statistics and settings are stored on your computer. They are not uploaded
          anywhere unless you sign in to an account, which syncs them between your computers.
        </li>
        <li>
          Some features use the internet. When they do, they send only what that feature needs, and the on-device
          alternatives are listed below.
        </li>
      </ul>

      <h2 id="who">Who we are</h2>
      <p>
        Kimochi is made by Hamish Macpherson, an individual developer in Canada. &ldquo;We&rdquo; on this page means
        him. The app&rsquo;s source code is published on <a href="https://github.com/hamstu/kimochi">GitHub</a> under
        the GPL-3.0 licence, so you can check everything described here.
      </p>

      <h2 id="local">What stays on your computer</h2>
      <ul>
        <li>
          <strong>Screen and window captures.</strong> Frames are held in memory while Kimochi reads them and are not
          saved to disk or uploaded, except to an online OCR service (Google Lens or cloud OCR) if you use one (see
          below).
        </li>
        <li>
          <strong>Recognised text and the Log.</strong> OCR results, the line history, sessions and reading statistics
          are stored in the app&rsquo;s data folder.
        </li>
        <li>
          <strong>Notebook.</strong> Characters, places and notes you add stay in the app&rsquo;s data folder.
        </li>
        <li>
          <strong>Dictionaries.</strong> Yomitan dictionaries you import are stored locally, and lookups run locally.
        </li>
        <li>
          <strong>Settings</strong>, including any API keys you enter for optional services, are saved in the
          app&rsquo;s data folder (for example <code>~/Library/Application Support/dev.kimochi.app/</code> on macOS).
        </li>
      </ul>
      <p>Deleting the app&rsquo;s data folder removes all of this. We never receive a copy of it.</p>

      <h2 id="online">What leaves your computer, and when</h2>
      <p>These features contact a server. Each one only does so when you use it.</p>

      <h3>Google Lens</h3>
      <p>
        Google Lens is the default engine for new installs. When it is selected and you scan (manually or with Auto
        OCR), Kimochi sends an image of the captured region straight from your computer to Google&rsquo;s Lens service
        at <code>lensfrontend-pa.googleapis.com</code> (the one Chrome uses for Google Lens) and receives the recognised
        text. The image does not pass through our servers, and we never see it. Google processes it under its own terms
        and <a href="https://policies.google.com/privacy">privacy policy</a>, which describe what it keeps.
      </p>

      <h3>Kimochi cloud OCR</h3>
      <p>
        Kimochi&rsquo;s cloud OCR is available when you are signed in to a Kimochi account (see{' '}
        <a href="#accounts">Accounts</a>). When it is selected, each scan (manual or with Auto OCR) sends an image of
        the captured region to our server at <code>kimochiapp.com</code>, hosted on Cloudflare Workers, which passes it
        to <a href="https://cloud.google.com/vision">Google Cloud Vision</a> for text recognition and returns the
        result. Our server does not store the images or the text; it only adds one to your monthly count. Cloudflare and
        Google process the request under their own terms; Google&rsquo;s policies describe how it handles images sent to
        Cloud Vision.
      </p>
      <p>
        If you would rather nothing leave your machine, choose an on-device engine in Settings &rarr; OCR: Screen AI
        (uses Chrome&rsquo;s built-in copy if present, or downloads once from Google), PaddleOCR, Apple Live Text
        (macOS), OneOCR (Windows), or for Japanese MeikiOCR, Manga OCR or VOCR6.
      </p>

      <h3>Text to speech</h3>
      <p>
        Read aloud is likewise available when you are signed in. When you play audio for a line, Kimochi sends that
        line&rsquo;s text and the selected voice to our server, which asks{' '}
        <a href="https://elevenlabs.io/privacy-policy">ElevenLabs</a> to generate speech and returns the audio. Only the
        text you choose to hear is sent. The generated audio is cached (in Cloudflare R2, named by a fingerprint of the
        voice and text, not by who asked) so the same line is not generated twice for anyone.
      </p>

      <h3>Downloads and updates</h3>
      <p>
        Kimochi&rsquo;s installers, its updates and the files it downloads later (on-device OCR and speech models, the
        dictionary engines, the text hookers) come from Kimochi&rsquo;s own download server, downloads.kimochiapp.com
        (Cloudflare R2), with the original host as the fallback: Hugging Face for the models and GitHub for the rest.
        (Screen AI uses Chrome&rsquo;s local copy when available, or downloads once from Google.) Whichever answers sees
        an ordinary download request from your IP address, and nothing about your captures is sent. Every file is
        checked against the fingerprint Kimochi expects before it is used.
      </p>

      <h3>Dictionary downloads</h3>
      <p>
        If you download a recommended dictionary from inside Kimochi, the file comes from Kimochi&rsquo;s download
        server or its publisher&rsquo;s host, for example Jitendex from downloads.kimochiapp.com (GitHub as the
        fallback) or a frequency list from jiten.moe. Dictionaries you import from a file involve no network at all.
      </p>

      <h3>Anki</h3>
      <p>
        Kimochi talks to Anki through the AnkiConnect add-on on your own computer (by default{' '}
        <code>127.0.0.1:8765</code>). Cards go straight to your Anki collection. If you sync Anki with AnkiWeb, that is
        between you and Anki.
      </p>

      <h3>Other optional features</h3>
      <ul>
        <li>
          <strong>VNDB import</strong> in the Notebook sends your search terms to <a href="https://vndb.org">VNDB</a>
          &rsquo;s public API to find a title and its characters.
        </li>
        <li>
          <strong>DeepL translation</strong>, if you add your own DeepL API key, sends the line you translate to DeepL
          under your account.
        </li>
        <li>
          <strong>Kimochi translation and explanations</strong>, when you are signed in and choose them, send the line
          (and, for explanations, the surrounding context the app includes in its prompt) to our server, which passes it
          to DeepL or to an AI model provider (Anthropic or OpenAI) through Cloudflare AI Gateway. The gateway keeps
          request logs, tagged with your account id, which we use to run the service and watch costs. Our server does
          not otherwise store the text.
        </li>
        <li>
          <strong>Explain</strong> with your own tool runs an AI command-line tool you have installed and signed in to
          yourself (Codex or Claude Code). The sentence you ask about is sent to that provider under your own account
          and its terms.
        </li>
        <li>
          <strong>Yomitan API helper.</strong> If you choose the Yomitan API dictionary option and install its optional
          native helper, the helper is downloaded from GitHub. Lookups then go to the Yomitan in your own browser, on
          your computer.
        </li>
        <li>
          <strong>Clipboard and WebSocket</strong> inputs and outputs only talk to programs on your own computer (or
          addresses you enter).
        </li>
        <li>
          <strong>Local stats API</strong> (off by default, in Settings &rarr; Stats) serves your reading statistics
          over HTTP on <code>127.0.0.1</code> only, or on your local network if you explicitly enable network access and
          require a key.
        </li>
      </ul>
      <p>
        Your operating system, graphics drivers and any third-party OCR runtime may have their own data practices; those
        are outside Kimochi&rsquo;s control.
      </p>

      <h2 id="browser-extension">The browser extension</h2>
      <p>
        The Kimochi browser extension (for Chrome, Edge, Arc, Brave and other Chromium browsers) lets the Kimochi app
        read the text in pictures on web pages. It works only together with the app on your own computer, and it never
        talks to any server itself.
      </p>
      <ul>
        <li>
          <strong>What it reads.</strong> Only pictures on pages where you turn it on (with its toolbar button or
          shortcut) and pick an area. With Auto on, it keeps reading the pictures in that area as they change, on that
          tab, until you turn it off. It does not read the text of the page, your form fields or your browsing history.
        </li>
        <li>
          <strong>Where it sends them.</strong> To the Kimochi app on the same computer, over a local connection to{' '}
          <code>127.0.0.1</code>. To get a picture it downloads the image from its address the way the page does, or
          takes a screenshot of the visible tab and crops it to the picture. The app then reads it with the OCR engine
          you chose, as described above (an on-device engine, or Google Lens or cloud OCR if you picked one of those),
          and adds the text to your Log.
        </li>
        <li>
          <strong>Page address and title.</strong> The extension tells the app the address and title of the page you are
          reading, so the app can put its lines in the right session and remember which session goes with which site.
          The app keeps that list (up to 300 pages) in its settings on your computer.
        </li>
        <li>
          <strong>Stored in your browser.</strong> Whether Auto is on, and, for the open tab only, where on the page you
          picked, so it can carry on after the page loads again. Nothing else.
        </li>
        <li>
          No analytics, tracking, advertising or remote code, and no data is sold or shared. Removing the extension
          removes what it stored in your browser.
        </li>
      </ul>

      <h2 id="accounts">Accounts</h2>
      <p>
        You can use Kimochi without an account. With a Kimochi Cloud plan (or its free trial), an account adds
        Kimochi&rsquo;s hosted services (cloud OCR, read aloud, translation and explanations, each within a monthly
        allowance) and sync of your sessions, notebook, presets and preferences between your computers. If you create
        one, we store:
      </p>
      <ul>
        <li>
          <strong>Who you are:</strong> your email address, the display name you choose, and either a hashed password
          (we never see or keep the password itself) or the id of the Google or Discord account you connect, plus the
          name and email it shares.
        </li>
        <li>
          <strong>Sign-ins:</strong> the browsers and Kimochi apps signed in to your account, with their device name,
          platform and when they were last used, so you can sign them out.
        </li>
        <li>
          <strong>Usage counts:</strong> how many scans, read-alouds, translations and explanations you used each month,
          to apply the allowances. Not the images or text themselves.
        </li>
        <li>
          <strong>Synced data, while a Kimochi app is signed in:</strong> your preferences (never your API keys or other
          secrets), presets, reading totals, and your sessions with their lines, notebook and captured images.
        </li>
      </ul>
      <p>
        This is kept on Cloudflare: account data and synced records in Cloudflare D1, images in Cloudflare R2. Emails we
        send (confirming your address, resetting a password) go through an email delivery service. We do not sell or
        share account data, or use it for advertising.
      </p>
      <p>
        You can download everything synced, delete it, or delete your whole account, from the{' '}
        <Link to="/account">account page</Link>. Deleting the account removes everything listed above straight away,
        including everything synced, and signs out every linked app.
      </p>

      <h2 id="website">This website</h2>
      <p>
        This site is a set of static pages plus the account pages. It runs no analytics or advertising. If you sign in,
        it sets one cookie that keeps you signed in (for up to 30 days of inactivity), and a short-lived one while you
        sign in with Google or Discord; otherwise it sets none. It remembers your light or dark theme choice in your
        browser&rsquo;s local storage, which never leaves your device.
      </p>
      <p>
        To show the right download, the download button checks Kimochi&rsquo;s own download server at{' '}
        <code>downloads.kimochiapp.com</code> (Cloudflare R2) first and falls back to GitHub&rsquo;s public API only if
        the download server doesn&rsquo;t answer; installers themselves download from{' '}
        <code>downloads.kimochiapp.com</code> first, with GitHub Releases as the fallback. Whichever answers sees your
        request (including your IP address) under Cloudflare&rsquo;s or{' '}
        <a href="https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement">
          GitHub&rsquo;s Privacy Statement
        </a>
        . The company hosting this site may keep standard server logs (such as IP address, page requested and browser)
        for security and operations; we do not use them to identify you.
      </p>

      <h2 id="children">Children</h2>
      <p>
        Kimochi is not directed at children and collects no personal information unless you create an account. If you
        are under the age at which you can consent to online services where you live, please use the optional online
        features with a parent or guardian&rsquo;s permission.
      </p>

      <h2 id="changes">Changes</h2>
      <p>
        If Kimochi starts sending anything new off your computer, this page will be updated before or alongside that
        release, and the date at the top will change. Significant changes will also be noted in the release notes. See
        also the <Link to="/terms">terms of use</Link>.
      </p>

      <h2 id="contact">Contact</h2>
      <p>
        Questions or concerns: email <a href="mailto:hamstu@gmail.com">hamstu@gmail.com</a>, or open an issue on{' '}
        <a href={ISSUES}>GitHub</a>.
      </p>
    </Prose>
  )
}
