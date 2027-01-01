import {hostName, version} from './config.js';
import {determine, report, replay, retryList, shouldReload} from './logic.mjs';
import {access, alarmName, createTakeover, menuId} from './takeover.mjs';
import {createBubble} from './bubble.mjs';
import {createForms} from './forms.mjs';
import {createArrivals} from './arrivals.mjs';
import {createSites} from './sites.mjs';
import {onTurnChange, whenActive} from './turn.mjs';

const {local, session} = chrome.storage;
const browser = /Edg\//.test(navigator.userAgent) ? 'edge' : 'chrome';
const key = id => 'download:'+id;
let latestTakeover;
let cachedTakeover;
const forms = chrome.webRequest && createForms(chrome.webRequest);
const arrivals = chrome.webRequest?.onCompleted && createArrivals(chrome.webRequest);
function listenForTakeover(enabled, keepObserved) {
  forms?.listen(enabled);
  arrivals?.listen(enabled, keepObserved);
}
function syncTakeoverListeners() {
  return whenActive(() => listenForTakeover((latestTakeover ?? cachedTakeover) !== false),
    () => listenForTakeover(false, true));
}
void syncTakeoverListeners();
void session.get('takeover').then(({takeover}) => {
  if (latestTakeover === undefined && takeover === false) {
    cachedTakeover = false;
    return syncTakeoverListeners();
  }
}).catch(() => {});
const ordinary = async () => Object.entries(await session.get(null))
  .filter(([id]) => id.startsWith('download:')).map(([, row]) => row);

// Serialize read/modify/write operations only. Filename decisions never wait for a replay.
let tail = Promise.resolve();
function queue(job) {
  tail = tail.then(job).catch(() => {});
  return tail;
}

async function send(payload) {
  const reply = await chrome.runtime.sendNativeMessage(hostName, {v:1, browser, ...payload});
  if (reply?.v !== 1 || typeof reply.status !== 'string') throw Error();
  sites.learn(reply.excluded);
  if (typeof reply.takeover === 'boolean') {
    latestTakeover = reply.takeover;
    void syncTakeoverListeners();
    void session.set({takeover:latestTakeover}).catch(() => {});
  }
  return reply;
}

const sites = createSites(chrome, {send, takenTasks:() => takeover.takenTasks()});

const attempt = row => report(row, async id => (await chrome.downloads.search({id}))[0], send);

async function reportPending({id, at}) {
  // complete() publishes a retry before removing the session row. Read in that order.
  const current = (await session.get(key(id)))[key(id)];
  if (current?.start === at) return true;
  const {pending = []} = await local.get('pending');
  return pending.some(row => row.id === id && row.start === at);
}

async function complete(id) {
  const row = (await session.get(key(id)))[key(id)];
  if (!row) return;
  const disk = await attempt(row).catch(() => 'retry');
  if (disk === 'active') return;
  if (disk === 'retry') {
    const {pending = []} = await local.get('pending');
    await local.set({pending:retryList([...pending,row], Date.now())});
  }
  await session.remove(key(id));
  if (disk !== 'retry') await takeover.checkDownload(id);
  if (disk !== 'discard' && disk !== 'retry') await connected(disk);
}

async function connected(disk) {
  const {pending = []} = await local.get('pending');
  const remaining = await replay(pending, Date.now(), attempt);
  if (remaining.length !== pending.length ||
      remaining.some((row,i) => row.refusals !== pending[i].refusals)) {
    await local.set({pending:remaining});
    for (const row of pending) {
      if (!remaining.some(r => r.id === row.id && r.start === row.start)) {
        await takeover.checkDownload(row.id);
      }
    }
  }
  await update(disk);
}

async function readManifestVersion() {
  try {
    const response = await fetch(chrome.runtime.getURL('manifest.json'), {cache:'no-store'});
    if (!response.ok) return;
    const {version:manifestVersion} = await response.json();
    if (typeof manifestVersion === 'string' && /^\d{1,5}(\.\d{1,5}){0,3}$/.test(manifestVersion)) {
      return manifestVersion;
    }
  } catch {}
}

async function update(disk) {
  const {tried, available, triedManifestVersions = []} = await local.get(['tried','available','triedManifestVersions']);
  disk ??= available;
  const programUpdate = shouldReload(version, disk, false, tried);
  const manifestVersion = await diskManifestVersion;
  const manifestUpdate = manifestVersion !== undefined && manifestVersion !== loadedManifestVersion &&
    !triedManifestVersions.includes(manifestVersion);
  if (!programUpdate && !manifestUpdate) return;
  const busy = (await chrome.downloads.search({state:'in_progress', limit:1})).length > 0;
  if (busy || (await ordinary()).length || await takeover.busy()) {
    if (programUpdate && available !== disk) await local.set({available:disk});
    return;
  }
  const attempts = {};
  if (programUpdate) attempts.tried = disk;
  if (manifestUpdate) attempts.triedManifestVersions = [...triedManifestVersions, manifestVersion];
  await local.set(attempts);
  chrome.runtime.reload();
}

async function hello(host) {
  const reply = await send({type:'hello', version, host});
  if (reply.status !== 'ok') throw Error();
  queue(() => connected(reply.disk));
  return reply;
}

function normal(item, suggest, cached = send) {
  let disk;
  return determine(item, suggest, async request => {
    const reply = await cached(request);
    disk = reply?.disk;
    return reply;
  }, row => session.set({[key(row.id)]:row})).then(() => {
    if (disk !== undefined) queue(() => connected(disk));
  });
}

const bubble = createBubble(chrome, {send});
const takeover = createTakeover(chrome, {
  browser, agent:navigator.userAgent, hello:() => hello(''), normal,
  announce:() => void bubble.announce(),
  takeForm:forms?.take, mayHaveArrived:arrivals?.mayHaveArrived, reportPending,
  leavesToBrowser:sites.leavesToBrowser,
  setting:async () => latestTakeover ?? (await session.get('takeover')).takeover,
  send:async request => {
    const reply = await send(request);
    if (reply.disk !== undefined) queue(() => update(reply.disk));
    return reply;
  },
});
chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
  void whenActive(() => takeover.filename(item, suggest).catch(() => {}), () => suggest());
  return true;
});

chrome.downloads.onChanged.addListener(({id,state,filename}) => {
  if (filename?.current) void takeover.placed(id)
    .then(taken => taken && queue(() => session.remove(key(id)))).catch(() => {});
  if (['interrupted','complete'].includes(state?.current)) queue(async () => {
    await takeover.ended(id);
    if (state.current === 'interrupted') await session.remove(key(id));
    else await complete(id);
    await update();
  });
});
chrome.downloads.onErased.addListener(id => queue(async () => {
  if (!takeover.handles(id)) await session.remove(key(id));
  await update();
}));
// The user is asked once whether OrielFolder may take over the downloads of all sites. Where
// takeover was switched off, an update of the extension does not bring it up again.
async function askAboutAllSites(reason) {
  const isOn = (await hello('')).takeover === true;
  const {siteQuestion} = await local.get('siteQuestion');
  if (siteQuestion !== undefined) return;
  if (isOn ? await chrome.permissions.contains(access) : reason !== 'install') return;
  await local.set({siteQuestion:'open'});
  await whenActive(() => bubble.open());
}

// The browser may close the bubble while it asks for the permission, so the worker finishes.
function allowAllSites() {
  return whenActive(async () => {
    const {siteQuestion} = await local.get('siteQuestion');
    if (siteQuestion !== 'allowing' || !await chrome.permissions.contains(access)) return;
    const reply = await send({type:'enable'});
    await local.set({siteQuestion:reply.status === 'ok' ? 'answered' : 'open'});
    return reply;
  });
}
chrome.permissions.onAdded?.addListener(() => void allowAllSites().catch(() => {}));

// Each answers a question of the bubble.
const answers = {
  hello:async ({host}) => ({...await hello(host), paused:await sites.pausedFor(host)}),
  pauseSite:({host, always}) => sites.pause(host, always === true),
  resumeSite:({host}) => sites.resume(host),
  allowAllSites,
  choose:({host}) => send({type:'choose', host}),
  recent:() => bubble.recent(),
  act:({id, action}) => send({type:'act', id, action}),
  drag:async ({id}) => typeof id === 'string' && /^\d+$/.test(id) ? send({type:'drag', id}) : null,
};
chrome.runtime.onMessage.addListener((message, sender, respond) => {
  const {type} = message;
  if (sender.url !== chrome.runtime.getURL('popup.html') || !Object.hasOwn(answers, type)) return;
  answers[type](message).then(reply => {
    respond(reply);
    if (type === 'choose') queue(() => connected(reply.disk));
  }, () => respond(null));
  return true;
});

// A worker may have stopped between a completion event and its acknowledgement.
queue(async () => {
  const {pending = []} = await local.get('pending');
  const live = retryList(pending, Date.now());
  if (live.length !== pending.length) await local.set({pending:live});
  // Recovery may already be waiting for this report. complete() leaves active downloads alone.
  for (const row of await ordinary()) await complete(row.id);
});
const greet = () => hello('').catch(() => {});
// An adopted file can be the last activity of this worker. Its report must not
// depend on another download or the user opening the bubble.
const recover = poll => takeover.wake(poll).then(() => queue(poll ? connected : update)).catch(() => {});
async function installMenu() {
  if (!chrome.contextMenus) return;
  await chrome.contextMenus.removeAll();
  await whenActive(() => {
    chrome.contextMenus.create({
      id:menuId, title:chrome.i18n.getMessage('downloadWithOriel'),
      contexts:['link','image','video','audio'], targetUrlPatterns:access.origins,
    }, () => { void chrome.runtime.lastError; });
  });
}
onTurnChange(() => {
  void syncTakeoverListeners();
  void installMenu().catch(() => {});
  void whenActive(() => {}, () => takeover.restIfIdle().catch(() => {}));
});
chrome.contextMenus?.onClicked.addListener((info, tab) => {
  // Skip whenActive so the permission request runs during the user's click gesture.
  void takeover.click(info, tab).then(() => queue(() => update())).catch(() => {});
});
chrome.alarms?.onAlarm.addListener(({name}) => {
  if (name === alarmName) void recover(true);
});
chrome.runtime.onInstalled.addListener(({reason}) => {
  void installMenu().catch(() => {});
  void whenActive(() => askAboutAllSites(reason).catch(() => {}));
  void whenActive(() => bubble.refresh());
});
chrome.runtime.onStartup.addListener(() => {
  void recover();
  void whenActive(greet);
  void whenActive(() => bubble.refresh());
});
// Chrome can run replaced worker files with the manifest it loaded before the replacement.
const loadedManifestVersion = chrome.runtime.getManifest().version;
const diskManifestVersion = readManifestVersion();
void recover();
void chrome.action.getBadgeText({}).then(text => {
  if (text) void bubble.refresh();
}).catch(() => {});
