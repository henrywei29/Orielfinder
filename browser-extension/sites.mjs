import {hostname} from './logic.mjs';

const lookEveryMs = 500;
// A save window may stay open for a while.
const longestMoveMs = 10 * 60000;
const webPages = new Set(['text/html','application/xhtml+xml']);

const covers = (site, host) => host === site || host.endsWith('.' + site);
const isCovered = (sites, host) => [...sites].some(site => covers(site, host));

// The sites whose downloads stay with the browser although takeover is on: those that the user
// has excluded for good, which OrielFolder stores, and those left alone for one download.
export function createSites(api, {send, takenTasks, clock = globalThis, now = Date.now}) {
  const {session} = api.storage;
  let excluded;
  const loaded = session.get(['excluded','skipOnce']).catch(() => ({}));
  const ready = loaded.then(stored => { excluded ??= stored.excluded ?? []; });
  const skipOnce = loaded.then(stored => new Set(stored.skipOnce ?? []));

  // Every answer of OrielFolder brings its list along.
  function learn(sites) {
    if (!Array.isArray(sites) || JSON.stringify(sites) === JSON.stringify(excluded)) return;
    excluded = sites;
    void session.set({excluded}).catch(() => {});
  }

  const keepSkips = skips => session.set({skipOnce:[...skips]}).catch(() => {});

  async function removeSkip(isMeant) {
    const skips = await skipOnce;
    const found = [...skips].filter(isMeant);
    for (const site of found) skips.delete(site);
    if (found.length) await keepSkips(skips);
    return found.length > 0;
  }

  // `askAgain` gets a fresh answer from OrielFolder: the site may have been allowed again in
  // its settings since the last one.
  async function leavesToBrowser(item, askAgain) {
    const hosts = [item.referrer, item.url, item.finalUrl].map(hostname).filter(Boolean);
    if (await removeSkip(site => hosts.some(host => covers(site, host)))) return true;
    await ready;
    const isExcluded = () => hosts.some(host => isCovered(excluded, host));
    if (!isExcluded()) return false;
    await askAgain();
    return isExcluded();
  }

  async function pausedFor(host) {
    await ready;
    if (isCovered(excluded, host)) return 'always';
    if (isCovered(await skipOnce, host)) return 'once';
  }

  // Resolves to true once the browser really receives the file. A page instead of the file
  // means that the address needs more than the browser can send again.
  async function arrives(id) {
    const end = now() + longestMoveMs;
    while (now() < end) {
      const [item] = await api.downloads.search({id});
      if (!item || item.state === 'interrupted') return false;
      if (webPages.has(item.mime?.split(';', 1)[0].trim().toLowerCase())) return false;
      if (item.filename && (item.state === 'complete' || item.bytesReceived > 0)) return true;
      await new Promise(resolve => clock.setTimeout(resolve, lookEveryMs));
    }
    return false;
  }

  async function discard(id) {
    const [item] = await api.downloads.search({id});
    if (item?.state === 'in_progress') await api.downloads.cancel(id);
    if (item?.state === 'complete') await api.downloads.removeFile(id).catch(() => {});
    await api.downloads.erase({id});
  }

  // OrielFolder gives up its copy only after the browser has started its own.
  async function moveToBrowser({task, url}) {
    const id = await api.downloads.download({url});
    if (await arrives(id).catch(() => false)) await send({type:'act', id:String(task), action:'cancel'});
    else await discard(id);
  }

  async function pause(host, always) {
    if (always && (await send({type:'exclude', host, excluded:true})).status !== 'ok') return {status:'none'};
    const reply = await send({type:'links', host, tasks:await takenTasks()});
    const running = reply.status === 'ok' ? reply.tasks : [];
    const movable = running.filter(({url}) => typeof url === 'string');
    const hasForm = movable.length < running.length;
    // Nobody waits for the moves. Each keeps its copy in OrielFolder if it fails.
    for (const download of movable) void moveToBrowser(download).catch(() => {});
    if (!always && (hasForm || !movable.length)) {
      const skips = await skipOnce;
      skips.add(host);
      await keepSkips(skips);
    }
    return {status:'ok', paused:await pausedFor(host), clickAgain:hasForm};
  }

  async function resume(host) {
    await removeSkip(site => covers(site, host));
    if (await pausedFor(host) === 'always') await send({type:'exclude', host, excluded:false});
    return {status:'ok', paused:await pausedFor(host)};
  }

  return {learn, leavesToBrowser, pausedFor, pause, resume};
}
