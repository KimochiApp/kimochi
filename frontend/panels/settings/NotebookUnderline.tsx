import type { ReactNode } from 'react'
import '@ui/overlay-text.css'
import './overlay-look.css'

/**
 * The underline of a Notebook entry (Settings → Overlay → Underline Notebook entries), as
 * ui/notebook-terms.js draws it: over the word whose element holds it.
 */
export const NotebookUnderline = ({ lit = false }: { lit?: boolean }): ReactNode => (
  <span className="notebook-mark overlay-look-notebook" data-lit={lit ? '' : undefined} />
)
