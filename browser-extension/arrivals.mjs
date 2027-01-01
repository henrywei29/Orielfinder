// onCompleted sees a paused download finish before its byte count updates.
// Cancelling a completed download can cancel the next one too (BUG-106).
const lifetime = 30000;
const limit = 200;

export function createArrivals(webRequest, clock = globalThis, now = () => performance.now()) {
  const arrivals = new Map();
  const filter = {urls:['http://*/*','https://*/*'], types:['main_frame','sub_frame','other']};
  let listening = false;
  let timer;

  function expire() {
    const at = now();
    for (const [url, until] of arrivals) {
      if (until > at) {
        timer = clock.setTimeout(expire, until - at);
        return;
      }
      arrivals.delete(url);
    }
    timer = undefined;
  }

  function completed({url}) {
    arrivals.delete(url);
    arrivals.set(url, now() + lifetime);
    if (arrivals.size > limit) arrivals.delete(arrivals.keys().next().value);
    timer ??= clock.setTimeout(expire, lifetime);
  }

  function listen(enabled, keepObserved = false) {
    if (enabled !== listening) {
      listening = enabled;
      if (enabled) webRequest.onCompleted.addListener(completed, filter);
      else webRequest.onCompleted.removeListener(completed);
    }
    // While yielding, a completion already observed can still protect a held download.
    if (!enabled && !keepObserved) {
      clock.clearTimeout(timer);
      timer = undefined;
      arrivals.clear();
    }
  }

  function mayHaveArrived(item) {
    // A URL can belong to several clicks. Protect every possible match until it expires.
    return arrivals.get(item.finalUrl || item.url) > now();
  }

  return {listen, mayHaveArrived};
}
