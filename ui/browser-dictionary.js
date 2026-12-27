// Kimochi's pop-up in the browser, answered by the dictionary in this window (Yomitan or OwOtan).
// The engine's own Yomitan API class does the work, so its templates, parser and media handling are
// the ones a card made in a game goes through. Each request gets its own response port, so tabs
// looking words up at once can't swap answers; no helper or native messaging port is started.
import { cardMarkers, yomitanAudio, yomitanCard } from './yomitan-card.js'

export async function browserDictionary(api, action, body) {
  if (!api) throw Error('Kimochi’s dictionary isn’t ready')
  if (action === 'setup' || action === 'ankiFields') {
    const full = await api('optionsGetFull')
    const options = full.profiles[full.profileCurrent].options
    const card = yomitanCard(options)
    if (action === 'setup') return { anki: card, ...yomitanAudio(options) }
    body = { ...body, markers: [...new Set([...body.markers, ...cardMarkers(card)])] }
  }
  const { YomitanApi } = await import('/js/comm/yomitan-api.js')
  const adapter = new YomitanApi(null, null)
  adapter._invoke = api
  let reply
  adapter._port = {
    postMessage: (message) => {
      reply = message
    }
  }
  await adapter._onMessage({ action, params: {}, body: JSON.stringify(body) })
  if (reply?.responseStatusCode !== 200) throw Error('The dictionary could not complete this lookup')
  return reply.data
}
