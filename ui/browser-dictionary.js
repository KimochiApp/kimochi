// Use the installed engine's own template renderer, parser and media handling.
// Each request gets a local response port so overlapping tabs can't swap answers.
// No external helper or native messaging port is started.
export async function browserDictionary(api, action, body) {
  if (!api) throw Error('Choose the built-in dictionary or set up the Yomitan API in Kimochi.')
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
  if (reply?.responseStatusCode !== 200) throw Error('The built-in dictionary could not complete this lookup.')
  return reply.data
}
