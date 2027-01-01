import {test} from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const identity = fs.readFileSync(new URL('../crates/oriel-core/src/identity.rs', import.meta.url), 'utf8');
const releaseId = identity.match(/pub const RELEASE:[^}]*extension_id: "([a-p]{32})"/)[1];

const settle = async () => { for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve)); };
const bubblePage = 'chrome-extension://self/popup.html';
let visits = 0;

// The installer writes `config.js`, so the worker is loaded with one of the test.
function workerModule(dev) {
  const config = "data:text/javascript,export const hostName='test.host', version='1.0'";
  const source = fs.readFileSync(new URL('worker.js', import.meta.url), 'utf8')
    .replace("'./config.js'", JSON.stringify(config))
    .replace("'./turn.mjs'", dev ? "'./dev-turn.mjs'" : "'./turn.mjs'")
    .replace(/from '(\.\/[^']+)'/g, (_, file) => `from '${new URL(file, import.meta.url)}'`);
  return 'data:text/javascript,' + encodeURIComponent(source + '\n//' + ++visits);
}

// As much of a browser as the worker needs to start.
async function start(answer = () => ({}), badge = '', cachedTakeover, {
  webRequest = true, loadedManifest = '1.3.1', diskManifest = loadedManifest, local = {}, item, granted = () => true,
  release, requestPermission = async () => true,
} = {}) {
  const sent = [];
  const listeners = {};
  const filters = {};
  const badges = [];
  const popups = [];
  const menus = new Set();
  const panels = [];
  const reads = [];
  const session = cachedTakeover === undefined ? {} : {takeover:cachedTakeover};
  const event = name => ({
    addListener:(listener, filter) => { listeners[name] = listener; filters[name] = filter; },
    removeListener:listener => { if (listeners[name] === listener) delete listeners[name]; },
  });
  const reloads = [];
  const storage = data => ({
    get:async keys => {
      reads.push(keys);
      return structuredClone(keys === null ? data : Object.fromEntries(
        [keys].flat().filter(key => Object.hasOwn(data, key)).map(key => [key, data[key]]),
      ));
    },
    set:async values => { Object.assign(data, structuredClone(values)); },
    remove:async key => { delete data[key]; },
  });
  const chrome = {
    action:{
      getBadgeText:async () => badge,
      setBadgeText:async ({text}) => { badges.push(text); },
      setBadgeBackgroundColor:async () => {},
      openPopup:async options => { popups.push(options); },
    },
    alarms:{get:async () => undefined, create:async () => {}, clear:async () => {}, onAlarm:event('alarm')},
    downloads:{
      search:async ({id, state}) => item && (id === undefined || id === item.id) &&
        (state === undefined || state === item.state) ? [{...item}] : [],
      pause:async () => { item.paused = true; },
      resume:async () => { item.paused = false; },
      setUiOptions:async ({enabled}) => { panels.push(enabled); }, download:async () => 1,
      erase:async () => { item.erased = true; },
      onDeterminingFilename:event('filename'), onChanged:event('changed'), onErased:event('erased'),
    },
    contextMenus:{onClicked:event('menu'), removeAll:async () => menus.clear(), create:({id}) => menus.add(id)},
    management: release && {
      get:async id => {
        assert.equal(id, releaseId);
        if (release.enabled === undefined) throw Error('not installed');
        return {id, enabled:release.enabled};
      },
      onEnabled:event('enabled'), onDisabled:event('disabled'),
      onInstalled:event('extensionInstalled'), onUninstalled:event('uninstalled'),
    },
    cookies:{getAll:async () => []},
    webRequest:webRequest ? {
      onBeforeRequest:event('request'), onBeforeSendHeaders:event('requestHeaders'),
      onHeadersReceived:event('responseHeaders'), onErrorOccurred:event('requestError'),
      onCompleted:event('completed'),
    } : undefined,
    i18n:{getMessage:key => key},
    permissions:{contains:async () => granted(), request:requestPermission, onAdded:event('permission')},
    runtime:{
      id:'self', getURL:file => 'chrome-extension://self/' + file,
      getManifest:() => ({version:loadedManifest}),
      reload:() => { reloads.push(structuredClone(local)); },
      sendNativeMessage:async (host, message) => {
        sent.push(message);
        return {v:1, status:'ok', ...await answer(message)};
      },
      onMessage:event('message'), onInstalled:event('installed'), onStartup:event('startup'),
    },
    storage:{local:storage(local), session:storage(session)},
    windows:{getLastFocused:async () => ({id:3, focused:true, state:'normal'})},
  };
  const original = globalThis.chrome;
  const originalFetch = globalThis.fetch;
  function leave() {
    globalThis.chrome = original;
    globalThis.fetch = originalFetch;
  }
  globalThis.chrome = chrome;
  globalThis.fetch = async url => {
    assert.equal(url, 'chrome-extension://self/manifest.json');
    if (diskManifest === null) throw Error('manifest unavailable');
    return {ok:true, json:async () => ({version:diskManifest, homepage_url:'https://portal.test/'})};
  };
  try {
    await import(workerModule(!!release));
    await settle();
  } catch (error) {
    leave();
    throw error;
  }
  const ask = async (message, url = bubblePage) => {
    let reply;
    const isAnswered = listeners.message(message, {url}, value => { reply = value; });
    await settle();
    return {isAnswered, reply};
  };
  return {sent, listeners, filters, badges, popups, reloads, session, menus, panels, reads, ask, leave};
}

const withoutFrame = ({v, browser, ...message}) => message;

const requestEvents = ['request','requestHeaders','responseHeaders','requestError','completed'];
const menuId = 'takeover-download';
const newDownload = () => ({id:7, url:'https://portal.test/file.zip', referrer:'https://portal.test/', filename:'file.zip',
  startTime:new Date().toISOString(), mime:'application/zip', totalBytes:8 * 1024 * 1024, bytesReceived:0, state:'in_progress'});

test('release enters takeover synchronously before its filename listener returns', async () => {
  const item = newDownload();
  const worker = await start(undefined, '', false, {item});
  try {
    worker.reads.length = 0;
    let asyncResponse;
    const done = new Promise(resolve => { asyncResponse = worker.listeners.filename(item, resolve); });
    assert.equal(asyncResponse, true);
    assert.deepEqual(worker.reads, [null], 'the takeover journal read started inline');
    await done;
    await settle();
  } finally { worker.leave(); }
});

for (const [variant, release] of [
  ['release', undefined],
  ['active Dev', {enabled:false}],
  ['Dev handling a stale menu click', {enabled:true}],
]) {
  test(`${variant} requests permission before the menu click listener returns`, async () => {
    let requests = 0;
    const worker = await start(undefined, '', false, {release, requestPermission:async () => {
      requests++;
      return false;
    }});
    try {
      worker.listeners.menu({menuItemId:menuId, linkUrl:newDownload().url}, {});
      assert.equal(requests, 1);
    } finally {
      await settle();
      worker.leave();
    }
  });
}

test('Dev yields new downloads and site questions while release is enabled, even after a host reply', async () => {
  const item = newDownload();
  const worker = await start(() => ({takeover:true}), '', true, {release:{enabled:true}, item, granted:() => false});
  try {
    assert.ok(requestEvents.every(event => !worker.listeners[event]));
    assert.deepEqual([...worker.menus], []);
    const calls = [];
    assert.equal(worker.listeners.filename(item, (...args) => calls.push(args)), true);
    worker.listeners.installed({reason:'install'});
    worker.listeners.startup();
    await settle();
    assert.deepEqual(calls, [[]]);
    assert.deepEqual(worker.sent, []);
    assert.equal(item.paused, undefined);
    assert.ok(!worker.panels.includes(false));
    assert.deepEqual(worker.popups, []);
    await worker.ask({type:'recent'});
    assert.ok(requestEvents.every(event => !worker.listeners[event]));
    assert.deepEqual([...worker.menus], []);
  } finally { worker.leave(); }
});

test('Dev completes a held download across a switch and restores intake on switch back', async () => {
  const release = {enabled:false};
  const local = {};
  const item = newDownload();
  let takeover = true;
  const worker = await start(({type}) => ({takeover, host:'portal.test',
    status:{where:'match', ready:'ok', adopt:'adopted', done:'received'}[type] ?? 'none'}),
    '', true, {release, item, local});
  try {
    assert.ok(requestEvents.every(event => worker.listeners[event]));
    assert.deepEqual([...worker.menus], [menuId]);
    await new Promise(resolve => worker.listeners.filename(item, resolve));
    assert.equal(item.paused, true);
    assert.equal(worker.panels.at(-1), false);
    worker.listeners.completed({url:item.url});
    release.enabled = true;
    worker.listeners.enabled({id:releaseId});
    await settle();
    assert.ok(requestEvents.every(event => !worker.listeners[event]));
    assert.deepEqual([...worker.menus], []);
    assert.equal(worker.panels.at(-1), false, 'do not show the panel while the held item is still moving');
    worker.listeners.changed({id:item.id, filename:{current:item.filename}});
    await settle();
    assert.equal(item.paused, false, 'an arrival already seen before the switch still protects the download');
    assert.equal(worker.sent.some(({type}) => type === 'take'), false);
    Object.assign(item, {state:'complete', fileSize:item.totalBytes, endTime:new Date().toISOString()});
    worker.listeners.changed({id:item.id, state:{current:'complete'}});
    await settle();
    assert.equal(worker.sent.filter(({type}) => type === 'adopt').length, 1);
    assert.equal(worker.sent.filter(({type}) => type === 'done').length, 1);
    assert.equal(item.erased, true);
    assert.equal(worker.panels.at(-1), true);

    release.enabled = false;
    worker.listeners.disabled({id:releaseId});
    await settle();
    assert.ok(requestEvents.every(event => worker.listeners[event]));
    assert.deepEqual([...worker.menus], [menuId]);

    worker.panels.length = 0;
    release.enabled = true;
    worker.listeners.extensionInstalled({id:releaseId});
    await settle();
    assert.deepEqual([...worker.menus], []);
    assert.deepEqual(worker.panels, [true]);
    release.enabled = undefined;
    worker.listeners.uninstalled(releaseId);
    await settle();
    assert.ok(requestEvents.every(event => worker.listeners[event]));
    assert.deepEqual([...worker.menus], [menuId]);
  } finally {
    release.enabled = false;
    takeover = false;
    await worker.ask({type:'recent'});
    worker.leave();
  }
});

test('fresh Dev workers read live state on startup and for each filename', async () => {
  const release = {enabled:false};
  for (const enabled of [true, false, undefined]) {
    release.enabled = enabled;
    const item = newDownload();
    const worker = await start(undefined, '', true, {release, item});
    try {
      assert.deepEqual([...worker.menus], enabled ? [] : [menuId]);
      assert.equal(requestEvents.every(event => !!worker.listeners[event] === !enabled), true);
      release.enabled = true;
      const calls = [];
      await new Promise(resolve => worker.listeners.filename(item, (...args) => { calls.push(args); resolve(); }));
      assert.deepEqual(calls, [[]]);
      assert.deepEqual(worker.sent, []);
    } finally { worker.leave(); }
  }
});

test('a delayed done and a refused done both protect the browser history from erase', async () => {
  for (const retry of [false,true]) {
    const item = {id:7, url:'https://cdn.test/file', referrer:'https://portal.test/',
      startTime:new Date().toISOString(), filename:'file.bin', mime:'application/zip',
      totalBytes:1024, bytesReceived:0, state:'in_progress'};
    const local = {};
    let finish;
    const worker = await start(({type}) => {
      if (type === 'where') return {status:'match',host:'portal.test'};
      if (type === 'adopt') return {status:'adopted'};
      if (type === 'done') return new Promise(resolve => { finish = resolve; });
      return {status:'ok', takeover:true};
    }, '', true, {item,local});
    try {
      await new Promise(resolve => worker.listeners.filename(item, resolve));
      worker.listeners.changed({id:7,filename:{current:item.filename}});
      await settle();
      Object.assign(item,{state:'complete',fileSize:1024,endTime:new Date().toISOString()});
      worker.listeners.changed({id:7,state:{current:'complete'}});
      await settle();
      assert.ok(!item.erased);
      finish({status:retry ? 'refused' : 'received'});
      await settle();
      assert.equal(worker.sent.filter(msg => msg.type === 'adopt').length, 1);
      assert.equal(!!item.erased, !retry);
      if (retry) {
        assert.equal(local.pending.length, 1);
        await worker.ask({type:'hello', host:''});
        assert.ok(!item.erased);
        finish({status:'received'});
        await settle();
        assert.equal(local.pending.length, 0);
        assert.ok(item.erased);
        assert.equal(worker.sent.filter(msg => msg.type === 'adopt').length, 1);
      }
    } finally { worker.leave(); }
  }
});

test('an adopted download still waiting for done after restart retries on the alarm', async () => {
  const at = Date.now() - 1000;
  const item = {id:7, startTime:new Date(at).toISOString(), filename:'file.bin',
    state:'complete', fileSize:1024, endTime:new Date().toISOString()};
  const local = {'takeover:100':{stage:'adopted',id:7,task:100,at},
    pending:[{id:7,start:at,host:'portal.test',refusals:1}]};
  let ready = false;
  const worker = await start(({type}) => {
    if (type === 'done') return {status:ready ? 'received' : 'refused'};
    return {status:'ok', takeover:true};
  }, '', true, {item, local});
  try {
    assert.ok(!item.erased);
    assert.ok(!worker.reloads.length);
    worker.listeners.alarm({name:'takeover'});
    await settle();
    assert.ok(!item.erased);
    assert.equal(local.pending[0].refusals, 2);
    ready = true;
    worker.listeners.alarm({name:'takeover'});
    await settle();
    assert.equal(local.pending.length, 0);
    assert.equal(local['takeover:100'], undefined);
    assert.ok(item.erased);
    assert.equal(worker.sent.filter(msg => msg.type === 'adopt').length, 0);
  } finally { worker.leave(); }
});

test('a worker without webRequest still offers a regular download', async () => {
  const item = {
    id:7, url:'https://portal.test/archive.zip', startTime:new Date().toISOString(),
    filename:'archive.zip', mime:'application/zip', totalBytes:5242880, bytesReceived:0, state:'in_progress',
  };
  const worker = await start(({type}) => ({takeover:true, status:type === 'take' ? 'refused' : 'ok'}),
    '', true, {webRequest:false, loadedManifest:'1.3.0', diskManifest:'1.3.1', item});
  try {
    assert.equal(typeof worker.listeners.filename, 'function');
    await new Promise(resolve => worker.listeners.filename(item, resolve));
    worker.listeners.changed({id:item.id, filename:{current:item.filename}});
    await settle();
    const offers = worker.sent.filter(({type}) => type === 'take');
    assert.equal(offers.length, 1);
    assert.equal(offers[0].url, item.url);
    assert.equal(Object.hasOwn(offers[0], 'form'), false);
    assert.deepEqual(worker.reloads, []);
  } finally { worker.leave(); }
});

test('a stale manifest reloads only once per disk version across worker starts', async () => {
  const local = {};
  for (const [diskManifest, expectedReloads] of [
    ['1.3.1', 1], ['1.3.1', 0], ['1.3.4', 1], ['1.3.1', 0],
  ]) {
    const worker = await start(undefined, '', undefined, {loadedManifest:'1.3.0', diskManifest, local});
    try {
      assert.equal(worker.reloads.length, expectedReloads);
      if (expectedReloads) assert.deepEqual(worker.reloads[0], local);
      assert.deepEqual(worker.session, {});
    } finally { worker.leave(); }
  }
  assert.deepEqual(local, {triedManifestVersions:['1.3.1', '1.3.4']});
});

test('a stale manifest waits until an active browser download ends', async () => {
  const item = {id:7, state:'in_progress'};
  const local = {};
  const worker = await start(undefined, '', undefined, {loadedManifest:'1.3.0', diskManifest:'1.3.1', item, local});
  try {
    assert.deepEqual(worker.reloads, []);
    assert.deepEqual(local, {});
    item.state = 'complete';
    worker.listeners.changed({id:item.id, state:{current:item.state}});
    await settle();
    assert.deepEqual(worker.reloads, [{triedManifestVersions:['1.3.1']}]);
  } finally { worker.leave(); }
});

test('an equal or unreadable manifest leaves the worker running without a reload', async () => {
  for (const diskManifest of ['1.3.1', null, 'https://portal.test/']) {
    const local = {};
    const worker = await start(undefined, '', undefined, {diskManifest, local});
    try {
      assert.deepEqual(worker.reloads, []);
      assert.deepEqual(local, {});
      assert.equal(typeof worker.listeners.filename, 'function');
    } finally { worker.leave(); }
  }
});

test('a newer program version still uses its own reload record', async () => {
  const local = {};
  const worker = await start(() => ({disk:'1.1'}), '', undefined, {diskManifest:null, local});
  try {
    await worker.ask({type:'hello'});
    await worker.ask({type:'hello'});
    assert.deepEqual(worker.reloads, [{tried:'1.1'}]);
  } finally { worker.leave(); }
});

test('a worker wakes without starting the host for a blank badge', async () => {
  const worker = await start();
  try {
    assert.deepEqual(worker.sent, []);
    assert.equal(typeof worker.listeners.request, 'function');
  } finally { worker.leave(); }
});

test('a worker refreshes a badge with an existing mark', async () => {
  const worker = await start(({type}) => type === 'progress' ? {working:2} : {}, '!');
  try {
    assert.deepEqual(worker.sent.map(withoutFrame), [{type:'progress'}]);
    assert.deepEqual(worker.badges, ['2']);
  } finally { worker.leave(); }
});

test('a cached off switch removes form listeners without asking the host on wake', async () => {
  const worker = await start(undefined, '', false);
  try {
    assert.deepEqual(worker.sent, []);
    assert.equal(worker.listeners.request, undefined);
    assert.equal(worker.listeners.completed, undefined);
  } finally { worker.leave(); }
});

test('replies turn form listeners off and back on with takeover', async () => {
  let takeover = false;
  const worker = await start(() => ({takeover}));
  try {
    const events = ['request','requestHeaders','responseHeaders','requestError','completed'];
    assert.ok(events.every(event => typeof worker.listeners[event] === 'function'));
    await worker.ask({type:'recent'});
    assert.ok(events.every(event => !worker.listeners[event]));
    takeover = true;
    await worker.ask({type:'recent'});
    assert.ok(events.every(event => typeof worker.listeners[event] === 'function'));
  } finally { worker.leave(); }
});

test('worker matches final arrivals in memory and clears them when takeover stops', async () => {
  for (const toggle of [false,true]) {
    const item = {id:7, url:'https://portal.test/from', finalUrl:'https://cdn.test/end',
      startTime:new Date().toISOString(), filename:'file.bin', mime:'application/zip',
      totalBytes:0, bytesReceived:0, state:'in_progress'};
    const local = {};
    let takeover = true;
    const worker = await start(({type}) => ({takeover, status:type === 'take' ? 'none' : 'ok'}),
      '', true, {item,local});
    try {
      assert.deepEqual(worker.filters.completed, {
        urls:['http://*/*','https://*/*'], types:['main_frame','sub_frame','other'],
      });
      worker.listeners.completed({url:item.finalUrl});
      if (toggle) {
        takeover = false;
        await worker.ask({type:'recent'});
        takeover = true;
        await worker.ask({type:'recent'});
      }
      await new Promise(resolve => worker.listeners.filename(item, resolve));
      worker.listeners.changed({id:7, filename:{current:item.filename}});
      await settle();
      assert.equal(worker.sent.some(msg => msg.type === 'take'), toggle);
      assert.ok(!JSON.stringify([local,worker.session]).includes(item.finalUrl));
      Object.assign(item, {state:'interrupted'});
      worker.listeners.changed({id:7,state:{current:'interrupted'}});
      takeover = false;
      await worker.ask({type:'recent'});
    } finally { worker.leave(); }
  }
});

test('the bubble reaches OrielFolder, and looking at the list updates the icon', async () => {
  const rows = [{id:'5'}];
  const worker = await start(({type}) => type === 'recent' ? {rows, working:1} : {news:'done'});
  try {
    worker.sent.length = 0;
    assert.deepEqual((await worker.ask({type:'recent'})).reply.rows, rows);
    assert.equal(worker.badges.at(-1), '1');
    await worker.ask({type:'act', id:'5', action:'pause', extra:1});
    await worker.ask({type:'choose', host:'portal.test'});
    assert.deepEqual(worker.sent.map(withoutFrame), [
      {type:'recent'}, {type:'act', id:'5', action:'pause'}, {type:'choose', host:'portal.test'},
    ]);
  } finally { worker.leave(); }
});

test('nobody but the bubble reaches OrielFolder, and only with its own questions', async () => {
  const worker = await start();
  try {
    worker.sent.length = 0;
    for (const [type, url] of [
      ['act', 'https://portal.test/'], ['recent', 'chrome-extension://self/other.html'],
      ['take', bubblePage], ['toString', bubblePage],
    ]) {
      assert.equal((await worker.ask({type, id:'5', action:'cancel'}, url)).isAnswered, undefined);
    }
    assert.deepEqual(worker.sent, []);
  } finally { worker.leave(); }
});

test('the drag reply forwards only the download id and stores no drag data', async () => {
  const local = {};
  const worker = await start(undefined, '', undefined, {local});
  try {
    worker.sent.length = 0;
    const id = '18446744073709551615';
    const privateValue = 'private-drag-test-value';
    const reply = await worker.ask({type:'drag', id, path:privateValue, name:privateValue, action:'open'});
    assert.equal(reply.reply.status, 'ok');
    const stored = () => JSON.stringify([local, worker.session]);
    assert.ok(!stored().includes(privateValue) && !stored().includes(id));
    for (const invalid of [privateValue, {path:privateValue}, 7, undefined]) {
      assert.equal((await worker.ask({type:'drag', id:invalid})).reply, null);
    }
    assert.deepEqual(worker.sent.map(withoutFrame), [{type:'drag', id}]);
    assert.ok(!stored().includes(privateValue) && !stored().includes(id));
  } finally { worker.leave(); }
});

test('without an answer the bubble is told so', async () => {
  const worker = await start(() => { throw Error('no host'); });
  try {
    assert.deepEqual(await worker.ask({type:'recent'}), {isAnswered:true, reply:null});
  } finally { worker.leave(); }
});

test('a download from the menu brings the bubble up', async () => {
  const worker = await start(({type}) => ({status:{take:'held', confirm:'taken'}[type] ?? 'ok'}));
  try {
    worker.listeners.menu({menuItemId:'takeover-download', linkUrl:'https://portal.test/a'}, {});
    await settle();
    await settle();
    assert.deepEqual(worker.popups, [{windowId:3}]);
    const {size, mime, url} = worker.sent.find(message => message.type === 'take');
    assert.equal(url, 'https://portal.test/a');
    assert.equal(size, undefined);
    assert.equal(mime, undefined);
  } finally { worker.leave(); }
});

test('the question about all sites comes up once, unless the answer is known', async () => {
  for (const [name, {reason, takeover, granted, siteQuestion}, isAsked] of [
    ['a fresh installation', {reason:'install', takeover:false, granted:true}, true],
    ['a fresh installation without access', {reason:'install', takeover:true, granted:false}, true],
    ['everything is allowed', {reason:'install', takeover:true, granted:true}, false],
    ['an update without access', {reason:'update', takeover:true, granted:false}, true],
    ['switched off before the update', {reason:'update', takeover:false, granted:false}, false],
    ['already answered', {reason:'install', takeover:true, granted:false, siteQuestion:'answered'}, false],
  ]) {
    const local = siteQuestion ? {siteQuestion} : {};
    const worker = await start(() => ({takeover}), '', undefined, {local, granted:() => granted});
    try {
      worker.listeners.installed({reason});
      await settle();
      assert.equal(worker.popups.length, isAsked ? 1 : 0, name);
      assert.equal(local.siteQuestion, isAsked ? 'open' : siteQuestion, name);
    } finally { worker.leave(); }
  }
});

test('takeover is switched on after the permission even if the bubble is gone', async () => {
  const local = {siteQuestion:'open'};
  let granted = false;
  let status = 'none';
  const worker = await start(({type}) => type === 'enable' ? {status, takeover:status === 'ok'} : {takeover:false},
    '', undefined, {local, granted:() => granted});
  const enabled = () => worker.sent.filter(({type}) => type === 'enable').length;
  const added = async () => { worker.listeners.permission({}); await settle(); };
  try {
    granted = true;
    await added();
    assert.equal(enabled(), 0, 'access given elsewhere is no answer');
    local.siteQuestion = 'allowing';
    await added();
    assert.deepEqual([enabled(), local.siteQuestion], [1, 'open'], 'OrielFolder did not answer');
    Object.assign(local, {siteQuestion:'allowing'});
    status = 'ok';
    await added();
    assert.deepEqual([enabled(), local.siteQuestion, worker.session.takeover], [2, 'answered', true]);
    await worker.ask({type:'allowAllSites'});
    assert.equal(enabled(), 2);
  } finally { worker.leave(); }
});

test('an excluded site never sees a pause, and the bubble knows it', async () => {
  const item = {
    id:7, url:'https://files.portal.test/archive.zip', startTime:new Date().toISOString(),
    filename:'archive.zip', mime:'application/zip', totalBytes:5242880, bytesReceived:0, state:'in_progress',
  };
  const worker = await start(({type}) => ({takeover:true, excluded:['portal.test'], status:type === 'take' ? 'none' : 'ok'}),
    '', true, {item});
  try {
    assert.equal((await worker.ask({type:'hello', host:'portal.test'})).reply.paused, 'always');
    assert.equal((await worker.ask({type:'hello', host:'other.test'})).reply.paused, undefined);
    await new Promise(resolve => worker.listeners.filename(item, resolve));
    await settle();
    assert.equal(item.paused, undefined);
    assert.equal(worker.sent.some(({type}) => type === 'take'), false);
  } finally { worker.leave(); }
});
