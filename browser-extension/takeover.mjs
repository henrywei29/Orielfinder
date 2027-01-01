import {locationRequest} from './logic.mjs';

export const access = {
  permissions:['cookies','contextMenus','alarms'],
  origins:['http://*/*','https://*/*'],
};
export const alarmName = 'takeover';
export const menuId = 'takeover-download';
const prefix = 'takeover:';
const maxAge = 30 * 86400000;
const budgetMs = 13000;
const filenameBudgetMs = 800;
// Without a save window the browser settles the place in about 0.1 seconds, and the first time
// after its start in up to 0.4. Nobody picks one in the save window this fast.
const saveWindowMs = 700;
const maxTasksPerMessage = 200;
const leaf = path => path.split(/[\\/]/).pop();
const webPages = new Set(['text/html','application/xhtml+xml']);
// A dangerous type, such as a program, is still a download the user asked for. The other
// verdicts are warnings about this very file, and only the browser can show them.
const allowedDangers = new Set([undefined, 'safe', 'accepted', 'file']);
const encoder = new TextEncoder();
const maxFormMessage = 4 * 1024 * 1024;

// After pause Chrome received up to 2 MiB more in tests. Double that margin because
// cancelling an already full download can also cancel the next click (BUG-106).
const finishInBrowserBytes = 4 * 1024 * 1024;
const retryDelays = [1000, 3000, 10000];
const adoptionLimit = 10 * 60000;

function nearlyComplete(item) {
  return item.totalBytes > 0 && item.totalBytes - (item.bytesReceived ?? 0) <= finishInBrowserBytes;
}

function httpUrl(raw) {
  try {
    const url = new URL(raw);
    if (['http:', 'https:'].includes(url.protocol) && !url.username && !url.password) return url;
  } catch {}
}

// `D:\one\two.pdf` for a file on this computer that is open in the browser.
function localPath(raw) {
  try {
    const url = new URL(raw);
    const path = decodeURIComponent(url.pathname).slice(1);
    if (url.protocol === 'file:' && !url.host && /^[a-z]:\//i.test(path)) return path.replaceAll('/', '\\');
  } catch {}
}

function sameSite(a, b) {
  if (!a || !b) return false;
  a = a.hostname.replace(/\.$/, '');
  b = b.hostname.replace(/\.$/, '');
  if (a === b) return true;
  const parentOf = (parent, child) => parent.includes('.') &&
    !/^[\d.]+$/.test(parent) && child.endsWith('.' + parent);
  return parentOf(a, b) || parentOf(b, a);
}

async function readCookies(api, urls, page, remaining) {
  const source = httpUrl(page);
  const unique = new Map();
  const keep = (cookie, target) => {
    if (cookie.sameSite === 'strict' && !sameSite(source, target)) return;
    const {name, value, domain, hostOnly, path, secure, expirationDate:expires} = cookie;
    unique.set(JSON.stringify([domain.toLowerCase().replace(/^\./, ''), path, name]),
      {name, value, domain, hostOnly, path, secure, expires});
  };
  for (const url of new Set(urls.filter(url => httpUrl(url)))) {
    if (remaining() <= 0) return;
    const target = httpUrl(url);
    for (const cookie of await api.cookies.getAll({url})) {
      if (!cookie.partitionKey) keep(cookie, target);
    }
    if (source && remaining() > 0) {
      for (const cookie of await api.cookies.getAll({url, partitionKey:{}})) {
        if (sameSite(source, httpUrl(cookie.partitionKey?.topLevelSite))) keep(cookie, target);
      }
    }
  }
  return [...unique.values()];
}

function taskNumber() {
  const [high, low] = globalThis.crypto.getRandomValues(new Uint32Array(2));
  return ((high & 0x1fffff) * 0x100000000 + low) || taskNumber();
}

export function createTakeover(api, {
  send, browser, agent, hello, normal, announce, nextTask = taskNumber,
  now = Date.now, clock = globalThis, takeForm = () => undefined,
  mayHaveArrived = () => false,
  leavesToBrowser = async () => false, reportPending = async () => false,
  setting = async () => (await api.storage.session.get('takeover')).takeover,
}) {
  const {local} = api.storage;
  const active = new Set();
  const downloads = new Set();
  const changed = new Set();
  const naming = new Map();
  const localFiles = new Map();
  let menuClicks = 0;
  const key = task => prefix + task;
  const rows = async () => Object.entries(await local.get(null))
    .filter(([id]) => id.startsWith(prefix)).map(([, row]) => row);
  const downloadRow = (journal, id, at) => journal.find(row => row.id === id && row.at === at);
  const write = row => local.set({[key(row.task)]:row});
  const timers = new Map();
  function clearTimer(task) {
    clock.clearTimeout(timers.get(task));
    timers.delete(task);
  }
  const remove = row => {
    clearTimer(row.task);
    return local.remove(key(row.task));
  };
  const lookup = async id => (await api.downloads.search({id}))[0];
  // Use the download's start time until cleanup, then use the timestamp for task expiry.
  async function originalCopy(row) {
    const item = await lookup(row.id);
    if (item && Date.parse(item.startTime) === row.at) return item;
  }
  const permitted = () => api.permissions.contains(access).catch(() => false);
  let recovery;
  let alarmTail = Promise.resolve();

  function alarmChange(change) {
    const next = alarmTail.then(change);
    alarmTail = next.catch(() => {});
    return next;
  }

  const arm = () => alarmChange(async () => {
    if (!await api.alarms.get(alarmName)) {
      await api.alarms.create(alarmName, {periodInMinutes:1});
    }
  });

  async function bounded(action, ms) {
    if (ms <= 0) return;
    let timer;
    try {
      return await Promise.race([
        new Promise(resolve => { timer = clock.setTimeout(resolve, ms); }),
        action(),
      ]);
    } catch {
      return undefined;
    } finally {
      clock.clearTimeout(timer);
    }
  }

  async function message(payload, ms) {
    const limit = payload.type === 'take' && payload.form ? maxFormMessage : 60000;
    if (encoder.encode(JSON.stringify({v:1,browser,...payload})).length > limit) return;
    const reply = await bounded(() => send(payload), ms);
    if (reply?.v === 1 && typeof reply.status === 'string') return reply;
  }

  // The browser's own panel stays out of the way only while a download may still move to
  // OrielFolder. Whatever the browser keeps must be visible there.
  const showPanel = enabled => api.downloads.setUiOptions?.({enabled}).catch(() => {});

  async function hidePanel(id) {
    const running = await api.downloads.search({state:'in_progress'});
    if (running.every(item => item.id === id || item.paused)) await showPanel(false);
  }

  async function resume(item) {
    // A rejected resume may be a cancellation, a network error or a completed file.
    // Starting a new GET here could undo a user's cancellation or duplicate a download.
    if (item?.paused && item.state === 'in_progress') await api.downloads.resume(item.id).catch(() => {});
  }

  // The browser says nothing about these files, so the bubble does. Nobody waits for it.
  const tell = (how, path, size, task) => void message({type:'kept', how, path, size, task}, 2000)
    .then(reply => { if (reply?.status === 'ok') announce(); });

  function forgetNaming(id) {
    const before = naming.get(id);
    if (before?.timer !== undefined) clock.clearTimeout(before.timer);
    naming.delete(id);
  }

  // For a download that OrielFolder has never heard of.
  async function giveBack(row) {
    forgetNaming(row.id);
    await showPanel(true);
    if (row.id !== undefined) {
      await resume(await originalCopy(row));
    }
    await remove(row);
  }

  async function readyToAdopt() {
    const ready = await message({type:'ready'}, 1000);
    return readyAllows(ready, true);
  }

  async function readyAllows(reply, automatic) {
    // A missing reply authorizes only a browser finish and a later adoption attempt.
    const allowed = reply === undefined ? automatic :
      reply.status === 'ok' && (!automatic || reply.takeover !== false);
    return allowed && await permitted();
  }

  async function release(row, {eligible, confirmSent}) {
    // OrielFolder may hold the very name that the browser is about to write.
    const drop = ms => message({type:'drop', task:row.task}, ms);
    let reply = await drop(2000);
    // A lost reply after confirm can hide a saved takeover. Keep the browser paused while asking again.
    if (!reply && confirmSent) reply = await drop(5000);
    if (reply?.status === 'taken') {
      await accept(row).catch(() => {});
      return true;
    }
    if (eligible) {
      await showPanel(true);
      await finishInBrowser(row);
    } else await giveBack(row);
    return false;
  }

  function schedule(row, delay) {
    clearTimer(row.task);
    timers.set(row.task, clock.setTimeout(() => {
      timers.delete(row.task);
      void checkDownload(row.id).catch(() => {});
    }, delay));
  }

  async function finishInBrowser({task, id, at}) {
    forgetNaming(id);
    const row = {task, id, at, stage:'finishing'};
    await write(row);
    await follow(row);
  }

  async function waitForBrowser(row, item) {
    if (row.since === undefined) {
      await resume(item);
      row.since = now();
      await write(row);
      item = await originalCopy(row);
    }
    if (item?.state === 'in_progress') {
      const delay = row.since + 1000 - now();
      if (delay > 0 && !item.paused) schedule(row, delay);
      else await showPanel(true);
    }
    return item;
  }

  async function follow(row, poll = false) {
    if (row.stage === 'adopted') return eraseAfterReport(row);
    let item = await originalCopy(row);
    if (row.stage === 'finishing' && item?.state === 'in_progress') {
      item = await waitForBrowser(row, item);
      if (item?.state === 'in_progress') return;
    }
    clearTimer(row.task);
    if (item?.state !== 'complete' || item.exists === false || !allowedDangers.has(item.danger) ||
        Date.parse(item.endTime) < row.at || !await permitted() || await setting() === false) {
      await showPanel(true);
      return remove(row);
    }
    if (row.stage === 'finishing') {
      row = {...row, stage:'adopting', since:now(), tries:0};
      await write(row);
    }
    return adopt(row, item, poll);
  }

  async function adopt(row, item, poll) {
    if (now() - row.since >= adoptionLimit) return keep(row, item);
    if (row.next > now()) return schedule(row, row.next - now());
    // After the short retries only the existing alarm may send another request.
    if (row.tries > retryDelays.length && !poll) return schedule(row, row.since + adoptionLimit - now());
    const reply = await message({
      type:'adopt', task:row.task, url:item.url, final:item.finalUrl || undefined,
      page:item.referrer || undefined, path:item.filename, size:item.fileSize,
    }, 2500);
    if (reply?.status === 'adopted') {
      const accepted = {...row, stage:'adopted'};
      await write(accepted);
      announce();
      return eraseAfterReport(accepted);
    }
    return retryAdoption(row, item, reply?.status);
  }

  async function retryAdoption(row, item, status) {
    const delay = retryDelays[row.tries++];
    if (!delay && status !== 'busy') return keep(row, item);
    row.next = delay ? now() + delay : undefined;
    await write(row);
    schedule(row, delay ?? row.since + adoptionLimit - now());
  }

  async function keep(row, item) {
    await remove(row);
    await showPanel(true);
    tell('finished', item.filename, item.fileSize, row.task);
  }

  async function eraseAfterReport(row) {
    // The rule report needs history to look up the path, including on retries.
    if (await reportPending(row)) return;
    const item = await originalCopy(row);
    if (item?.state === 'complete') await api.downloads.erase({id:row.id});
    await remove(row);
  }

  async function accept(row, notify = false) {
    const accepted = {...row, stage:'taken'};
    await write(accepted);
    if (notify) announce();
    await finish(accepted);
  }

  async function finish(row) {
    // OrielFolder already owns the download. An arrival can still race the short
    // confirm window (usually about 0.1 seconds) after our last check.
    if (row.id !== undefined) {
      const item = await originalCopy(row);
      if (item?.paused && item.state === 'in_progress') await api.downloads.cancel(row.id);
      if (item?.paused || item?.state === 'interrupted') await api.downloads.erase({id:row.id});
    }
    const {task, sites} = row;
    await write({task, sites, at:now(), stage:'taken', ...(row.form && {form:true})});
  }

  async function makeRow(url, final, id, at = now()) {
    let task;
    do { task = nextTask(); } while ((await local.get(key(task)))[key(task)] || active.has(task));
    active.add(task);
    return {
      task, id, stage:'asking', at,
      sites:[...new Set([url, final].map(value => httpUrl(value)?.hostname).filter(Boolean))],
    };
  }

  // Checkpoints precede browser side effects. A reply that the task is durably
  // accepted grants permission to discard the browser's copy.
  async function handOver(item, row, automatic) {
    const deadline = now() + budgetMs;
    const remaining = () => deadline - now();
    const time = limit => Math.min(limit, remaining());
    let eligible = false;
    let confirmSent = false;
    async function requestAcceptance() {
      await arm();
      await write({...row, stage:'asking'});
      const ready = await message({type:'ready'}, time(1000));
      const allowed = await readyAllows(ready, automatic);
      eligible = automatic && allowed;
      if (!ready || !allowed || remaining() <= 0) return false;
      const cookies = await bounded(
        () => readCookies(api, [item.url, item.final], item.page, remaining), remaining());
      if (!cookies) return false;
      const held = await message({type:'take', task:row.task, ...item, agent, cookies}, time(7000));
      if (held?.status !== 'held' || remaining() <= 0) return false;
      if (automatic) {
        const copy = await originalCopy(row);
        if (copy?.state !== 'in_progress' || mayHaveArrived(copy)) return false;
      }
      await write({...row, stage:'confirming'});
      const confirm = () => {
        const timeout = time(2000);
        if (timeout <= 0) return;
        confirmSent = true;
        return message({type:'confirm', task:row.task}, timeout);
      };
      const confirmed = await confirm() ?? await confirm();
      return confirmed?.status === 'taken' && remaining() > 0;
    }
    try {
      if (!await requestAcceptance().catch(() => false)) return await release(row, {eligible, confirmSent});
      await accept(row, true).catch(() => {});
      return true;
    } finally {
      active.delete(row.task);
    }
  }

  async function restIfIdle() {
    const moving = (await rows()).some(row => row.id !== undefined);
    if (!active.size && !moving) await showPanel(true);
    await alarmChange(async () => {
      if (!active.size && !(await rows()).length && !active.size) await api.alarms.clear(alarmName);
    });
  }

  // Stops the bytes, but not the browser's own steps: it still picks the name and folder, and
  // still opens its save window. That window comes only after `suggest`, so `placed` goes on.
  // Resolves to the journal row once the download is held.
  async function hold(item, started, form) {
    if (downloads.has(item.id)) return;
    downloads.add(item.id);
    let row;
    try {
      // Another filename callback may have written a row while this one waited for permissions.
      if (downloadRow(await rows(), item.id, started)) return;
      row = await makeRow(item.url, item.finalUrl || undefined, item.id, started);
      row.stage = 'placing';
      if (form) row.form = true;
      await arm();
      const current = await originalCopy(row);
      if (current?.state !== 'in_progress' || current.paused) return;
      await write(row);
      await api.downloads.pause(item.id);
      await hidePanel(item.id);
      const before = {name:item.filename, mime:item.mime, form, at:now()};
      if (form) before.timer = clock.setTimeout(() => { before.form = undefined; }, 30000);
      naming.set(item.id, before);
      return row;
    } catch {
      if (row) await giveBack(row).catch(() => {});
    } finally {
      active.delete(row?.task);
      unlock(item.id);
    }
  }

  function shouldFinishInBrowser(item) {
    return item.state === 'complete' || (item.paused && (nearlyComplete(item) || mayHaveArrived(item)));
  }

  // The browser knows where the file goes, or the user has closed the save window.
  // Resolves to true once the download belongs to OrielFolder.
  async function placed(row) {
    const {id} = row;
    active.add(row.task);
    try {
      const item = await originalCopy(row);
      if (!item || item.state === 'interrupted' || !allowedDangers.has(item.danger)) {
        await giveBack(row);
        return false;
      }
      // The save window still owns the filename decision.
      if (!item.filename) return false;
      if (shouldFinishInBrowser(item)) {
        if (await readyToAdopt()) await finishInBrowser(row);
        else await giveBack(row);
        return false;
      }
      if (!item.paused) {
        await giveBack(row);
        return false;
      }
      const before = naming.get(id);
      const mime = before?.mime?.trim() || undefined;
      if ((row.form && !before?.form) || (!(item.totalBytes > 0) && !mime)) {
        await giveBack(row);
        return false;
      }
      const picked = !before || now() - before.at >= saveWindowMs;
      forgetNaming(id);
      return await handOver({
        url:item.url, final:item.finalUrl || undefined, page:item.referrer || undefined,
        name:(picked ? leaf(item.filename) : before.name) || undefined,
        place:picked ? item.filename : undefined,
        size:item.totalBytes, mime,
        ...(before?.form && {form:before.form}),
      }, row, true);
    } finally {
      active.delete(row.task);
    }
  }

  // A completion can arrive while resume, UI changes or a native reply are in flight.
  // Coalesce events per download and always re-read Chrome's latest state.
  function unlock(id) {
    downloads.delete(id);
    if (changed.delete(id)) void checkDownload(id).catch(() => {});
  }

  async function checkDownload(id, poll = false) {
    if (downloads.has(id)) {
      changed.add(id);
      return false;
    }
    downloads.add(id);
    try {
      const journal = (await rows()).filter(row => row.id === id);
      let row = journal[0];
      if (journal.length > 1) {
        const current = await lookup(id);
        row = downloadRow(journal, id, Date.parse(current?.startTime)) ?? row;
      }
      if (row?.stage === 'placing') return await placed(row);
      if (row && ['finishing','adopting','adopted'].includes(row.stage)) await follow(row, poll);
      return false;
    } finally {
      unlock(id);
      await restIfIdle();
    }
  }

  async function ended(id) {
    await localFileEnded(id);
    await checkDownload(id);
  }

  // Asked to save a file into the folder where it already is, the browser cancels at once
  // and says nothing. A user who cancels in the save window needs longer.
  async function localFileEnded(id) {
    const file = localFiles.get(id);
    if (!file || !localFiles.delete(id) || now() - file.at >= saveWindowMs) return;
    const item = await lookup(id);
    if (item?.state === 'interrupted' && item.error === 'USER_CANCELED') tell('already', file.path);
  }

  async function filename(item, suggest) {
    const deadline = now() + budgetMs;
    let suggested = false;
    let held;
    const once = (...args) => {
      if (suggested) return;
      suggested = true;
      // Only now may the browser open its save window. The wait before says nothing about the user.
      for (const file of [held && naming.get(item.id), localFiles.get(item.id)]) if (file) file.at = now();
      suggest(...args);
    };
    const timer = clock.setTimeout(once, budgetMs);
    const remaining = () => deadline - now() - filenameBudgetMs;
    let location;
    let asked = false;
    const fallback = () => suggested ? undefined : normal(item, once, asked ? () => location : undefined);
    try {
      const started = Date.parse(item.startTime);
      if (Number.isFinite(started) && downloadRow(await rows(), item.id, started)) {
        await fallback();
        return;
      }
      const form = takeForm(item.finalUrl || item.url);
      const path = localPath(item.url);
      if (path && await setting() === true) localFiles.set(item.id, {path, at:now()});
      const mime = item.mime?.split(';', 1)[0].trim().toLowerCase();
      if (!Number.isFinite(started) || !httpUrl(item.url) || (item.finalUrl && !httpUrl(item.finalUrl)) ||
          item.byExtensionId === api.runtime.id || item.incognito || item.paused ||
          mime === 'application/x-chrome-extension' || (webPages.has(mime) && !form) ||
          ![undefined,'safe','accepted'].includes(item.danger) ||
          form === null || (!(item.totalBytes > 0) && !mime)) {
        await fallback();
        return;
      }
      const enabled = await setting().catch(() => false);
      const request = locationRequest(item);
      if (enabled !== true) {
        if (!request) {
          await fallback();
          if (enabled === undefined) void hello().catch(() => {});
          return;
        }
        const lookupDeadline = now() + filenameBudgetMs;
        asked = true;
        location = await message(request, filenameBudgetMs);
        if (location?.takeover !== true) {
          // Reuse the old filename budget for both the lookup and saving its result.
          await bounded(fallback, lookupDeadline - now());
          return;
        }
      }
      const askAgain = () => message({type:'ready'}, filenameBudgetMs);
      if ((enabled === true || location?.takeover === true) && await permitted() &&
          // Some sites do not survive a pause, so theirs must not even start.
          !await leavesToBrowser(item, askAgain) &&
          remaining() > 0) held = await hold(item, started, form);
      if (held && enabled === true) {
        // The switch may have been turned off since the last answer. Find out before the
        // browser opens its save window.
        const reply = await message(request ?? {type:'ready'}, filenameBudgetMs);
        if (request) {
          asked = true;
          location = reply;
        }
        if (reply?.takeover === false) {
          await giveBack(held);
          await restIfIdle();
        }
      }
      await fallback();
    } catch {
      await fallback();
    } finally {
      clock.clearTimeout(timer);
      once();
      if (!held) void showPanel(true);
    }
  }

  async function click(info, tab) {
    if (info.menuItemId !== menuId || tab?.incognito) return;
    const url = info.linkUrl || info.srcUrl;
    if (!httpUrl(url)) return;
    menuClicks++;
    async function offer() {
      // Request directly from the click handler while the browser gesture is active.
      if (!await api.permissions.request(access)) return false;
      return handOver({url, page:info.pageUrl || undefined, asked:true}, await makeRow(url), false);
    }
    try {
      // Downloads started by this extension are excluded from automatic takeover.
      if (!await offer().catch(() => false)) await api.downloads.download({url});
    } finally {
      menuClicks--;
      void restIfIdle().catch(() => {});
    }
  }

  async function recoverRow(row) {
    const confirmSent = row.stage === 'confirming';
    if (confirmSent) {
      const reply = await message({type:'confirm', task:row.task}, 2000);
      if (reply?.status === 'taken') {
        await accept(row);
        return;
      }
    }
    if (row.stage === 'taken') await finish(row);
    else {
      const eligible = row.id !== undefined && await readyToAdopt();
      await release(row, {eligible, confirmSent});
    }
  }

  async function refreshTasks(taken) {
    for (let i = 0; i < taken.length; i += maxTasksPerMessage) {
      const batch = taken.slice(i, i + maxTasksPerMessage);
      const reply = await message({type:'tasks', tasks:batch.map(row => row.task)}, 2000);
      if (reply?.status !== 'ok' || !Array.isArray(reply.tasks)) continue;
      const known = new Map(batch.map(row => [row.task, row]));
      for (const result of reply.tasks) {
        const row = known.get(result?.task);
        if (!row) continue;
        known.delete(row.task);
        if (result.state === 'gone') await remove(row);
        if (result.state === 'waiting' && await permitted()) {
          const ready = await message({type:'ready'}, 1000);
          if (ready?.status !== 'ok') continue;
          const urls = row.sites.map(site => 'https://' + site + '/');
          const until = now() + 2000;
          const cookies = await bounded(() => readCookies(api, urls, undefined, () => until - now()), 2000);
          if (cookies) await message({type:'cookies', task:row.task, agent, cookies}, 2000);
        }
      }
    }
  }

  function wake(poll = false) {
    recovery ??= (async () => {
      const journal = await rows();
      if (journal.length) await arm().catch(() => {});
      for (const row of journal) {
        if (active.has(row.task) || downloads.has(row.id)) continue;
        if (['placing','finishing','adopting','adopted'].includes(row.stage)) {
          await checkDownload(row.id, poll).catch(() => {});
          continue;
        }
        if (row.stage === 'taken' && row.id === undefined) {
          if (now() - row.at >= maxAge) await remove(row);
          continue;
        }
        active.add(row.task);
        if (row.id !== undefined) downloads.add(row.id);
        try {
          await recoverRow(row);
        } catch {
          // Keep the checkpoint for the next alarm.
        } finally {
          active.delete(row.task);
          unlock(row.id);
        }
      }
      const remaining = await rows();
      if (poll) await refreshTasks(remaining.filter(row => row.stage === 'taken' && !row.form &&
        row.id === undefined && now() - row.at < maxAge && !active.has(row.task)));
      await restIfIdle();
    })().finally(() => { recovery = undefined; });
    return recovery;
  }

  // The downloads of this browser that OrielFolder may still be working on.
  async function takenTasks() {
    const taken = (await rows()).filter(row => row.stage === 'taken' && row.id === undefined);
    return taken.sort((a, b) => b.at - a.at).slice(0, maxTasksPerMessage).map(row => row.task);
  }

  return {
    filename, placed:checkDownload, ended, click, wake, takenTasks, checkDownload, restIfIdle,
    handles: id => downloads.has(id),
    busy: async () => menuClicks > 0 || active.size > 0 || (await rows()).some(row => row.stage !== 'taken' ||
      row.id !== undefined),
  };
}
