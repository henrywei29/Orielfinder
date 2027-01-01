const colors = {working:'#1668dc', done:'#0f7b0f', failed:'#c42b1c'};
const signs = {done:'✓', failed:'!'};

// The icon tells how many downloads go on and how they ended. The bubble under it lists them.
// OrielFolder knows both, so nothing is stored here.
export function createBubble(api, {send, clock = globalThis}) {
  let timer;

  function mark(reply) {
    const state = reply?.working > 0 ? 'working' : reply?.news;
    const text = state === 'working' ? String(reply.working) : signs[state] ?? '';
    if (text) {
      void api.action.setBadgeBackgroundColor({color:colors[state]}).catch(() => {});
      void api.action.setBadgeTextColor?.({color:'#ffffff'}).catch(() => {});
    }
    void api.action.setBadgeText({text}).catch(() => {});
  }

  // OrielFolder says when the next look is worth it. It never comes after the browser would
  // have stopped this worker.
  function follow(reply) {
    clock.clearTimeout(timer);
    mark(reply);
    if (Number.isFinite(reply?.next)) timer = clock.setTimeout(() => void refresh(), reply.next);
  }

  async function refresh() {
    follow(await send({type:'progress'}).catch(() => undefined));
  }

  async function recent() {
    const reply = await send({type:'recent'});
    follow(reply);
    return reply;
  }

  // The bubble takes the keyboard, so it never comes up in front of another program or over
  // a full-screen page. Then the icon has to do.
  async function open() {
    try {
      const {focused, state, id} = await api.windows.getLastFocused();
      if (focused && state !== 'fullscreen') await api.action.openPopup({windowId:id});
    } catch {
      // It is already open, or this browser is too old for it.
    }
  }

  return {
    refresh, recent, open,
    announce: () => Promise.all([open(), refresh()]),
  };
}
