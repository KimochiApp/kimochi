/**
 * Onboarding window entry. The guide sits in the same panel chrome as every other Kimochi window
 * (`PanelShell`: title bar, drag region, pin, minimize, close), with the HashRouter its steps
 * navigate with.
 */
import '@ui/install-pointer-dedupe'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { HashRouter } from 'react-router'
import '../kit/kit.css'
import '../shell/panel.css'
import Providers from './providers'
import PanelShell from '../shell/PanelShell'
import WelcomeApp from '../welcome/WelcomeApp'
import { reportError, reportUncaughtErrors } from './reportErrors'
import { ensureJapaneseFont } from './jpFont'
import { WindowErrorBoundary } from '../shell/WindowErrorBoundary'

// A blank guide is otherwise silent: its errors go to the diagnostics record, as the panels' do.
reportUncaughtErrors('welcome')
ensureJapaneseFont()

createRoot(document.getElementById('root')!, {
  onUncaughtError: (error) => reportError('welcome', 'render', error)
}).render(
  <StrictMode>
    <WindowErrorBoundary window="welcome">
      <Providers>
        <PanelShell label="welcome" title="Welcome to Kimochi">
          <HashRouter>
            <WelcomeApp />
          </HashRouter>
        </PanelShell>
      </Providers>
    </WindowErrorBoundary>
  </StrictMode>
)
