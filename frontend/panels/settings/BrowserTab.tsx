/**
 * Settings → Browser Extension: what the Kimochi browser extension does, its connection
 * (src-tauri/src/browser_bridge.rs), and how to install it: from the Chrome Web Store once the
 * listing is approved, or by hand from the folder Kimochi keeps for it (Load unpacked).
 */
import { useEffect, useState, type ReactNode } from 'react'
import { Check, Copy, ExternalLink, FolderOpen } from 'lucide-react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import {
  Badge,
  Button,
  Callout,
  IconButton,
  Select,
  SettingsPage,
  SettingsRow,
  SettingsSection,
  StatusDot,
  Switch,
  Tooltip
} from '@kit'
import type { DictionaryEngine } from '@ui/settings'
import { lookupKeyChoices, lookupKeyLabel, lookupKeyWord } from '@ui/lookup-key'
import { useCapabilities } from '../../bridge/capabilities'
import { DICTIONARY_ENGINES, useDictionaryEngine } from '../../bridge/dictionaryEngine'
import { useSetting } from '../../bridge/useSetting'
import { browserExtensionFolder, useBrowserBridge } from '../../bridge/browserBridge'
import { writeTextSelf } from '@texthooker/lib/clipboardWrite'
import appIcon from '../../assets/app-icon.svg'
import { BrowserDemoArt } from './BrowserDemoArt'
import './browser-tab.css'

/** The listing (browser-extension/store/LISTING.md). Until it is approved the link stays off. */
const STORE_URL = 'https://chromewebstore.google.com/detail/aciakombihkdppgjigibggnmoninegjm'
const STORE_LIVE = false

const visit = (url: string): void => void openUrl(url).catch(() => undefined)

/** The pop-up dictionaries that read the text the extension puts on pictures, in their stores. */
const DICTIONARIES = [
  { name: 'Yomitan', url: 'https://chromewebstore.google.com/detail/likgccmbimhjbgkjambclfkhldnlhbnn' },
  { name: 'Hachidori', url: 'https://chromewebstore.google.com/detail/mikpaebfdmidjnopgffchicnmoahhcbe' },
  { name: '10ten', url: 'https://chromewebstore.google.com/detail/pnmaklegiibbioifkmfkgpfnmdehdfan' }
]

/** The dictionaries Kimochi can look words up in itself, so its pop-up can show them on a web page
 *  (`source` in src-tauri/src/browser_popup.rs); the others only have their own pop-ups. */
const POPUP_ENGINES: readonly DictionaryEngine[] = ['yomitan', 'owotan', 'custom-api']

/** A value to copy (a browser address, the folder's path), with its copy button. */
function CopyValue({ value, label }: { value: string; label: string }): ReactNode {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 2000)
    return () => clearTimeout(timer)
  }, [copied])
  return (
    <span className="browser-copy">
      <code className="browser-copy-value">{value}</code>
      <IconButton
        label={copied ? 'Copied' : `Copy ${label}`}
        size="sm"
        variant="ghost"
        onClick={() =>
          void writeTextSelf(value).then(
            () => setCopied(true),
            () => undefined
          )
        }
      >
        {copied ? <Check /> : <Copy />}
      </IconButton>
    </span>
  )
}

function Step({ n, title, children }: { n: number; title: ReactNode; children?: ReactNode }): ReactNode {
  return (
    <li className="browser-step">
      <span className="browser-step-n k-num" aria-hidden>
        {n}
      </span>
      <div className="browser-step-body">
        <span className="browser-step-title">{title}</span>
        {children}
      </div>
    </li>
  )
}

export function BrowserTab(): ReactNode {
  const [enabled, setEnabled] = useSetting<boolean>('browserExtension.enabled', true)
  const mac = useCapabilities().os === 'macos'
  const [popup, setPopup] = useSetting<boolean>('browserExtension.popup', false)
  const [storedKey, setLookupKey] = useSetting<string>('browserExtension.lookupKey', 'alt')
  const [overlayKey] = useSetting<string>('overlayLookupKey', 'shift')
  // Held in a web page, so a modifier: no mouse buttons, which pages use themselves.
  const keys = lookupKeyChoices(mac, 'unsupported')
  const lookupKey = keys.find((key) => key === storedKey) ?? 'alt'
  const [engine] = useDictionaryEngine()
  const popupWorks = POPUP_ENGINES.includes(engine)
  const ownPopup = popup && popupWorks
  const status = useBrowserBridge()
  const [folder, setFolder] = useState<string | null>(null)
  const [folderError, setFolderError] = useState<string | null>(null)
  useEffect(() => {
    let alive = true
    browserExtensionFolder(false).then(
      (path) => alive && setFolder(path),
      (error: unknown) => alive && setFolderError(String(error))
    )
    return () => {
      alive = false
    }
  }, [])

  const connected = status.connected ?? 0
  const state = !enabled
    ? { tone: 'neutral' as const, text: 'Off' }
    : status.error
      ? { tone: 'danger' as const, text: status.error }
      : connected
        ? {
            tone: 'ok' as const,
            text: `Connected: ${[...new Set(status.browsers ?? [])].join(', ') || 'your browser'}`
          }
        : { tone: 'neutral' as const, text: 'Waiting for the extension' }

  return (
    <SettingsPage title="Browser Extension" className="browser-page">
      <header className="browser-hero">
        <img className="browser-hero-icon" src={appIcon} alt="" width={56} height={56} draggable={false} />
        <div className="browser-hero-text">
          <h2 className="browser-hero-title">Read text in browser tabs and pictures</h2>
          <p className="browser-hero-summary">
            For Chrome, Edge and other Chromium browsers. Kimochi has to be running.
          </p>
        </div>
      </header>
      <div className="browser-intro">
        <figure className="browser-demo">
          <BrowserDemoArt />
          <figcaption className="browser-demo-caption">
            Click Kimochi in the toolbar, then a picture, or drag over an area. Hold{' '}
            {lookupKeyWord(ownPopup ? lookupKey : overlayKey, mac)} to look words up.
          </figcaption>
        </figure>
        <Callout tone={ownPopup ? undefined : 'warn'} className="browser-needs">
          <p className="browser-needs-title">
            {ownPopup ? 'Pop-up dictionaries still work too' : 'Your browser needs a pop-up dictionary'}
          </p>
          <p className="browser-needs-text">
            {ownPopup
              ? 'Hold Shift to use one of these in your browser instead:'
              : popupWorks
                ? 'Use one of these, or turn on Kimochi’s pop-up below:'
                : 'It looks up the words Kimochi reads. Any of these works:'}
          </p>
          <span className="browser-needs-links">
            {DICTIONARIES.map((dictionary) => (
              <button
                key={dictionary.name}
                type="button"
                className="browser-needs-link"
                onClick={() => visit(dictionary.url)}
              >
                {dictionary.name}
                <ExternalLink aria-hidden />
              </button>
            ))}
          </span>
        </Callout>
      </div>

      <SettingsSection title="Connection">
        <SettingsRow
          label="Connect to the browser extension"
          controlId="browser-extension-enabled"
          description="Lets the extension send Kimochi the pictures and areas you pick."
        >
          <Switch
            id="browser-extension-enabled"
            checked={enabled}
            onCheckedChange={(value) => void setEnabled(value)}
          />
        </SettingsRow>
        {enabled ? (
          <SettingsRow label="Status">
            <span className="settings-status">
              <StatusDot tone={state.tone} />
              {state.text}
            </span>
          </SettingsRow>
        ) : null}
      </SettingsSection>

      <SettingsSection title="Looking words up">
        <SettingsRow
          label="Look up words in Kimochi’s pop-up"
          controlId="browser-extension-popup"
          description={
            popupWorks
              ? 'Uses the dictionaries and Anki setup you already have in Kimochi.'
              : `Not with ${DICTIONARY_ENGINES[engine].name}, which only has its own pop-up.`
          }
        >
          <Switch
            id="browser-extension-popup"
            checked={ownPopup}
            disabled={!popupWorks}
            onCheckedChange={(value) => void setPopup(value)}
          />
        </SettingsRow>
        {ownPopup ? (
          <SettingsRow
            label="Lookup key"
            description={
              lookupKey === 'shift'
                ? 'A dictionary in your browser that also uses Shift will open at the same time.'
                : 'Hold it over a word in the browser.'
            }
          >
            <Select
              aria-label="Lookup key"
              value={lookupKey}
              onValueChange={(key) => void setLookupKey(key)}
              options={keys.map((value) => ({ value, label: lookupKeyLabel(value, mac) }))}
            />
          </SettingsRow>
        ) : null}
      </SettingsSection>

      <SettingsSection title="Install">
        <SettingsRow
          label="Chrome Web Store"
          badge={STORE_LIVE ? undefined : <Badge tone="warn">Pending approval</Badge>}
          description={STORE_LIVE ? 'Updates itself.' : 'Until Google approves it, install it by hand below.'}
        >
          {STORE_LIVE ? (
            <Button size="sm" variant="primary" onClick={() => visit(STORE_URL)}>
              <ExternalLink />
              Open the store
            </Button>
          ) : (
            <Tooltip content="Available once Google approves the listing">
              <span tabIndex={0}>
                <Button size="sm" disabled>
                  <ExternalLink />
                  Open the store
                </Button>
              </span>
            </Tooltip>
          )}
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="Install by hand"

        grouped={false}
        footnote="After Kimochi updates, click the reload arrow on its card on the extensions page."
      >
        <ol className="browser-steps k-settings-group">
          <Step n={1} title="Open your browser's extensions page">
            <span className="browser-step-detail">
              Paste this into the address bar (Edge: edge://extensions, Brave: brave://extensions).
            </span>
            <CopyValue value="chrome://extensions" label="address" />
          </Step>
          <Step n={2} title="Turn on Developer mode">
            <span className="browser-step-detail">At the top right (in Edge, in the left sidebar).</span>
          </Step>
          <Step n={3} title="Click Load unpacked and choose this folder">
            {folder ? (
              <span className="browser-folder">
                <CopyValue value={folder} label="folder path" />
                <Button
                  size="sm"
                  onClick={() => {
                    setFolderError(null)
                    void browserExtensionFolder().catch((error: unknown) => setFolderError(String(error)))
                  }}
                >
                  <FolderOpen />
                  Show folder
                </Button>
              </span>
            ) : null}
            {folderError ? <span className="browser-step-detail browser-step-error">{folderError}</span> : null}
          </Step>
          <Step n={4} title="Pin Kimochi and try it">
            <span className="browser-step-detail">
              Pin it from the puzzle-piece menu, click it (or press Alt+K), then click a picture or drag over an area.
            </span>
          </Step>
        </ol>
      </SettingsSection>
    </SettingsPage>
  )
}
