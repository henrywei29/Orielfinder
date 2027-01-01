import {test} from 'node:test';
import assert from 'node:assert/strict';
import {determine} from './logic.mjs';
import {alarmName, createTakeover, menuId} from './takeover.mjs';
import {createForms} from './forms.mjs';
import {createArrivals} from './arrivals.mjs';

const start = 1800000000000;
const url = new URL('/signed-route?probe=one', 'https://portal.test').href;
const finalUrl = new URL('/attachment?probe=two', 'https://files.portal.test').href;
const referrer = new URL('/account', 'https://portal.test').href;
const sample = {
  id:7, url, finalUrl, referrer, startTime:new Date(start).toISOString(),
  filename:'runtime-sample.bin', mime:'application/octet-stream', totalBytes:5242880, bytesReceived:0,
  paused:false, state:'in_progress', danger:'safe',
};
const inRuleFolder = {filename:'one/two/runtime-sample.bin', conflictAction:'uniquify'};
const fixtureCookie = {
  name:'test-auth-cookie', value:'fixture-cookie-canary', domain:'portal.test',
  hostOnly:true, path:'/', secure:true, expirationDate:1900000000.5, sameSite:'lax',
};
const browserFolder = 'C:\\Browser\\';
const form = {type:'application/x-www-form-urlencoded', origin:'https://origin.test', body:btoa('form=fixture')};
const wait = () => new Promise(resolve => setImmediate(resolve));
const frozen = () => new Promise(() => {});
const copy = val => JSON.parse(JSON.stringify(val));

class Timer {
  now = start;
  events = new Map();
  next = 0;
  setTimeout(fn, delay) {
    this.events.set(++this.next, {fn, at:this.now + delay});
    return this.next;
  }
  clearTimeout(id) {
    this.events.delete(id);
  }
  async advance(ms) {
    const end = this.now + ms;
    while (true) {
      const next = [...this.events].sort((a,b) => a[1].at - b[1].at)[0];
      if (!next || next[1].at > end) break;
      const [id, {fn, at}] = next;
      this.events.delete(id);
      this.now = at;
      fn();
      await wait();
    }
    this.now = end;
    await wait();
  }
}

function fixture(options = {}) {
  const trace = [];
  const snapshots = [];
  const local = {};
  const session = {takeover:true};
  if ('setting' in options) session.takeover = options.setting;
  // The browser fills in the path only once it has settled the place.
  const item = {...sample, filename:'', ...options.item};
  const items = new Map([[item.id, item]]);
  const offers = new Set();
  const accepted = new Set();
  const recorded = new Set();
  const suggested = [];
  const native = [];
  const cookieQueries = [];
  const restarts = [];
  let panel = true;
  let announced = 0;
  let alarm, firstStop, counter = 99;
  let clock = new Timer();
  let permissions = options.permissions !== false;
  const listeners = new Map();
  const webRequest = Object.fromEntries([
    'onBeforeRequest','onBeforeSendHeaders','onHeadersReceived','onErrorOccurred','onCompleted',
  ].map(name => [name, {
    addListener(callback) { listeners.set(name, callback); },
    removeListener() { listeners.delete(name); },
  }]));

  function privacy() {
    const data = JSON.stringify({local, session});
    for (const value of [url, finalUrl, referrer, sample.filename, fixtureCookie.name, fixtureCookie.value,
      ...Object.values(form), 'application/zip']) {
      assert.ok(!data.includes(value), 'an extension checkpoint retained sensitive fixture data');
    }
    for (const [key, row] of Object.entries(local)) {
      if (key.startsWith('takeover:')) {
        const fields = ['task','id','stage','at','since','tries','next'];
        if (!['finishing','adopting','adopted'].includes(row.stage)) fields.push('sites','form');
        assert.ok(Object.keys(row).every(k => fields.includes(k)));
      }
    }
    snapshots.push(data);
  }

  function checkpoint(label, value) {
    trace.push(label);
    if (options.stop === label && !firstStop) {
      firstStop = label;
      clock.events.clear();
      return frozen();
    }
    return Promise.resolve(value);
  }

  const storage = (data, scope) => ({
    async get(keys) {
      // Exercise key order independently of the order in which checkpoints were written.
      if (keys === null) return copy(Object.fromEntries(Object.keys(data).sort().map(key => [key, data[key]])));
      return copy(Object.fromEntries([keys].filter(k => k in data).map(k => [k, data[k]])));
    },
    async set(values) {
      Object.assign(data, copy(values));
      privacy();
      return checkpoint(scope === 'local' ? Object.values(values)[0].stage : 'session');
    },
    async remove(key) {
      delete data[key];
      privacy();
      return checkpoint('remove');
    },
  });
  const chrome = {
    runtime:{id:'self'},
    storage:{local:storage(local, 'local'), session:storage(session, 'session')},
    permissions:{
      async contains() { return permissions; },
      async request() {
        if (options.denied) return false;
        permissions = true;
        return true;
      },
    },
    alarms:{
      async get() { return alarm; },
      async create(name, data) {
        assert.equal(name, alarmName);
        assert.deepEqual(data, {periodInMinutes:1});
        await checkpoint('arm');
        alarm = data;
      },
      async clear(name) {
        assert.equal(name, alarmName);
        alarm = undefined;
      },
    },
    downloads:{
      async search(query) {
        return [...items.values()].filter(item => Object.entries(query).every(([k,v]) => item[k] === v))
          .map(copy);
      },
      async setUiOptions({enabled}) { panel = enabled; },
      async pause(id) {
        assert.ok(alarm, 'pause must follow a completed alarm creation');
        const current = items.get(id);
        assert.equal(current.paused, false);
        current.paused = true;
        return checkpoint('pause');
      },
      async resume(id) {
        if (options.resumeFails) {
          Object.assign(items.get(id), {paused:false, state:'interrupted'});
          throw Error('fixture connection interrupted');
        }
        items.get(id).paused = false;
        return checkpoint('resume');
      },
      async cancel(id) {
        trace.push('cancel-attempt');
        if (options.cancelFails) throw Error('fixture cancel failed');
        Object.assign(items.get(id), {state:'interrupted', paused:false});
        return checkpoint('cancel');
      },
      async erase({id}) {
        items.delete(id);
        return checkpoint('erase', [id]);
      },
      async download({url}) {
        restarts.push(url);
        const id = 77 + restarts.length;
        items.set(id, {...sample, id, url, paused:false, byExtensionId:'self'});
        return checkpoint('browser-download', id);
      },
    },
    cookies:{
      async getAll(query) {
        cookieQueries.push(query);
        return checkpoint('cookies-read', options.cookies?.(query) ??
          (query.partitionKey ? [] : [{...fixtureCookie}]));
      },
    },
  };
  const answer = (status, extra) => ({v:1, status, takeover:options.replySetting ?? true, ...extra});
  async function send(request) {
    native.push(copy(request));
    const {type, task} = request;
    await checkpoint('send-' + type);
    const custom = await options.native?.(request, {answer, offers, accepted, native});
    if (custom !== undefined) return custom;
    switch (type) {
      case 'adopt': return answer('adopted');
      case 'where': return answer('match', {host:'portal.test', folder:'one/two'});
      case 'ready': return answer('ok');
      case 'take':
        // This fake site can require a login or only serve the redirected request.
        if (options.noFile || (options.login && !request.cookies.some(c => c.name === fixtureCookie.name)) ||
            (options.oneUse && request.final !== finalUrl)) return answer('none');
        offers.add(task);
        return checkpoint('held', answer('held'));
      case 'confirm':
        if (offers.delete(task)) accepted.add(task);
        if (!accepted.has(task)) return answer('none');
        if (options.loseConfirm && native.filter(request => request.type === 'confirm').length === 1) {
          return frozen();
        }
        return checkpoint('confirmed', answer('taken'));
      case 'drop':
        offers.delete(task);
        return answer('ok');
      default: return answer('ok');
    }
  }

  function boot() {
    const timer = clock;
    const forms = createForms(webRequest, timer);
    const arrivals = createArrivals(webRequest, timer, () => timer.now);
    forms.listen(true);
    arrivals.listen(true);
    return createTakeover(chrome, {
      announce() { announced++; },
      browser:'chrome', agent:'fixture', nextTask:options.nextTask ?? (() => options.task ?? ++counter),
      clock:timer, now:() => timer.now,
      takeForm:options.takeForm ?? forms.take,
      mayHaveArrived:arrivals.mayHaveArrived,
      leavesToBrowser:options.leavesToBrowser,
      reportPending:options.reportPending,
      send:async request => {
        const reply = await send(request);
        if (request.type === 'adopt' && reply?.status === 'adopted') recorded.add(request.task);
        if (typeof reply?.takeover === 'boolean') {
          await chrome.storage.session.set({takeover:reply.takeover});
        }
        return reply;
      },
      hello:() => send({type:'hello'}).then(reply => chrome.storage.session.set({takeover:reply.takeover})),
      normal:(item, suggest, cached) => determine(item, suggest, cached ?? send,
        row => chrome.storage.session.set({['download:'+row.id]:row})),
    });
  }
  let worker = boot();
  // What the browser does once it has an answer, and after its save window if there is one.
  async function settle(id, path) {
    const current = items.get(id);
    if (current?.state !== 'in_progress' || current.filename) return;
    current.filename = path ?? browserFolder + sample.filename;
    if (current.mime === 'application/zip') current.mime = 'application/x-zip-compressed';
    await worker.placed(id);
  }
  return {
    item, items, local, session, chrome, native, cookieQueries, restarts, suggested,
    accepted, snapshots, trace,
    network:(name, details) => listeners.get(name)?.(details),
    types:() => native.map(msg => msg.type),
    settle,
    ended:id => worker.ended(id),
    placed:id => worker.placed(id),
    panel:() => panel,
    announced:() => announced,
    async begin(item) {
      await worker.filename({...item, filename:sample.filename},
        (...args) => suggested.push({at:clock.now, args}));
      if (!options.saveWindow) await settle(item.id);
    },
    click:info => worker.click({menuItemId:menuId, ...info}),
    wake:poll => worker.wake(poll),
    busy:() => worker.busy(),
    takenTasks:() => worker.takenTasks(),
    tick:ms => clock.advance(ms),
    alarm:() => alarm,
    // The worker goes to sleep and wakes up while the browser itself keeps running.
    reboot() {
      worker = boot();
      return worker.wake();
    },
    restart() {
      assert.equal(firstStop, options.stop);
      clock = new Timer();
      // Without an answer the browser goes on by itself.
      for (const item of items.values()) item.filename ||= browserFolder + sample.filename;
      worker = boot();
      return worker.wake();
    },
    assertCopy() {
      assert.equal(panel, true, 'the browser panel was left hidden');
      assert.ok([...items.values()].every(item => !item.paused), 'a browser copy was left paused');
      // Let both fake transfer engines finish any copy they still own.
      for (const item of items.values()) {
        if (item.state === 'in_progress') item.state = 'complete';
      }
      assert.ok(accepted.size || recorded.size || [...items.values()].some(item => item.state === 'complete'));
    },
  };
}

test('unknown-size downloads use the website MIME before Chrome changes it', async () => {
  for (const takeForm of [undefined, () => form]) {
    const f = fixture({item:{mime:'application/zip', totalBytes:-1}, takeForm});
    await f.begin(f.item);
    const take = f.native.find(message => message.type === 'take');
    assert.equal(take?.mime, 'application/zip');
    assert.deepEqual(take?.form, takeForm ? form : undefined);
    assert.equal(f.accepted.size, 1);
    assert.ok(f.trace.indexOf('cancel') > f.trace.indexOf('confirmed'));
  }
});

function navigation(f, {
  id = '1', method = 'POST', address = finalUrl, body = {formData:{batch:['file']}},
  type = form.type, origin = form.origin, response = 'application/zip', attachment = true, statusCode = 200,
} = {}) {
  const request = {requestId:id, url:address, method};
  f.network('onBeforeRequest', {...request, requestBody:body});
  const requestHeaders = [{name:'Content-Type', value:type}, {name:'Origin', value:origin}];
  f.network('onBeforeSendHeaders', {...request, requestHeaders});
  const responseHeaders = [{name:'Content-Type', value:response}];
  if (attachment) responseHeaders.push({name:'Content-Disposition', value:'attachment; filename="archive.zip"'});
  f.network('onHeadersReceived', {...request, statusCode, responseHeaders});
}

test('POST navigation delivers escaped form bytes and the observed headers to take exactly once', async () => {
  const f = fixture({item:{mime:'application/zip', totalBytes:-1}});
  navigation(f, {body:{formData:{
    '打包&':['中 文','a&b', new Uint8Array([0xff, 0x20, 0x2b, 0x7e, 0x2a]).buffer],
  }}});
  // onCompleted can precede the filename callback for a short file.
  f.network('onCompleted', {requestId:'1'});
  await f.begin(f.item);
  const escaped = '%E6%89%93%E5%8C%85%26';
  const previous = f.native.find(message => message.type === 'take');
  assert.deepEqual(previous.form, {
    type:form.type, origin:form.origin,
    body:btoa(`${escaped}=%E4%B8%AD+%E6%96%87&${escaped}=a%26b&${escaped}=%FF+%2B%7E*`),
  });
  assert.ok(f.trace.indexOf('erase') > f.trace.indexOf('confirmed'));
  assert.ok(f.snapshots.every(snapshot => !snapshot.includes(previous.form.body)));

  const other = {...f.item, id:99, filename:'', state:'in_progress', paused:false, mime:'application/zip'};
  f.items.set(other.id, other);
  await f.begin(other);
  assert.equal(f.native.filter(message => message.type === 'take' && message.form).length, 1);
});

test('303 forgets the POST and 307 matches the last URL with the original body', async () => {
  for (const method of ['GET','POST']) {
    const f = fixture();
    navigation(f, {address:url, statusCode:method === 'GET' ? 303 : 307});
    navigation(f, {method});
    await f.begin(f.item);
    const take = f.native.find(message => message.type === 'take');
    assert.equal(take.final, finalUrl);
    assert.equal(take.form?.body, method === 'POST' ? btoa('batch=file') : undefined);
  }
});

test('multipart, files, excessive form data and API errors never pause the browser', async () => {
  for (const input of [
    {type:'multipart/form-data; boundary=some', body:{formData:{image:['a']}}},
    {type:'text/plain', body:{raw:[{file:'sample.bin'}]}},
    {type:'text/plain', body:{raw:[{bytes:new ArrayBuffer(2 * 1024 * 1024 + 1)}]}},
    {body:{formData:{data:['a'.repeat(2 * 1024 * 1024)]}}},
    {body:{error:'body unavailable'}},
    {type:''},
  ]) {
    const f = fixture();
    navigation(f, input);
    await f.begin(f.item);
    assert.equal(f.trace.includes('pause'), false);
    assert.equal(f.types().includes('take'), false);
    assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder]]);
  }
});

test('raw bytes from a single form submission are kept in order', async () => {
  const f = fixture();
  navigation(f, {id:'2', type:'text/plain', body:{raw:[
    {bytes:new Uint8Array([0, 255]).buffer}, {bytes:new Uint8Array([10, 65]).buffer},
  ]}});
  await f.begin(f.item);
  assert.deepEqual(f.native.find(message => message.type === 'take').form, {
    type:'text/plain', origin:form.origin, body:btoa('\x00\xff\nA'),
  });
});

test('ambiguous submissions to one URL all stay in the browser', async () => {
  const f = fixture();
  navigation(f);
  navigation(f, {id:'2', body:{formData:{batch:['other']}}});
  await f.begin(f.item);

  const other = {...sample, id:99, filename:''};
  f.items.set(other.id, other);
  await f.begin(other);

  assert.equal(f.trace.includes('pause'), false);
  assert.equal(f.types().includes('take'), false);
  assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder], [inRuleFolder]]);
});

test('a form permits a native message above the ordinary limit and refuses above 4 MiB', async () => {
  for (const [length, expected] of [[64 * 1024,true], [4 * 1024 * 1024,false]]) {
    const f = fixture({takeForm:() => ({...form, body:'A'.repeat(length)})});
    await f.begin(f.item);
    assert.equal(f.types().includes('take'), expected);
    f.assertCopy();
  }
});

test('login pages, errors, timeout and a sixth submission all forget the older body', async () => {
  for (const reason of ['html','xhtml','error','expired','capacity']) {
    const f = fixture();
    navigation(f, {
      attachment:false, response:{html:'text/html; charset=utf-8', xhtml:'application/xhtml+xml'}[reason],
    });
    if (reason === 'error') f.network('onErrorOccurred', {requestId:'1'});
    if (reason === 'expired') await f.tick(30000);
    if (reason === 'capacity') {
      for (let id = 2; id <= 6; id++) navigation(f, {id:String(id), address:finalUrl + id});
    }
    await f.begin(f.item);
    assert.equal(f.native.find(message => message.type === 'take').form, undefined, reason);
  }
});

test('an unreplayable form or unknown automatic MIME and size stays in the browser', async () => {
  for (const options of [{takeForm:() => null}, {item:{mime:'', totalBytes:-1}}]) {
    const f = fixture(options);
    await f.begin(f.item);
    assert.equal(f.trace.includes('pause'), false);
    assert.equal(f.types().includes('take'), false);
    assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder]]);
  }
});

test('a form lost on worker restart goes back to the browser without a take', async () => {
  const f = fixture({saveWindow:true, takeForm:() => form});
  await f.begin(f.item);
  assert.equal(f.item.paused, true);
  await f.reboot();
  await f.settle(f.item.id);
  assert.equal(f.types().includes('take'), false);
  f.assertCopy();
});

test('forms resume the browser copy on refusal, offline or disabled without a GET fallback', async () => {
  for (const options of [
    {noFile:true}, {native:request => request.type === 'ready' ? null : undefined}, {replySetting:false},
  ]) {
    const f = fixture({...options, takeForm:() => form});
    await f.begin(f.item);
    f.assertCopy();
    const interrupted = fixture({...options, takeForm:() => form, resumeFails:true});
    await interrupted.begin(interrupted.item);
    assert.equal(interrupted.item.state, 'interrupted');
    assert.deepEqual(interrupted.restarts, []);
    assert.ok(interrupted.native.filter(request => request.type === 'take').length <= 1);
  }
});

test('paused copy remains until durable confirmation; redirected authenticated download is handed over', async () => {
  const f = fixture({oneUse:true, login:true});
  await f.begin(f.item);
  assert.deepEqual(f.types(), ['where','ready','take','confirm']);
  assert.deepEqual(f.native[2], {
    type:'take', task:100, url, final:finalUrl, page:referrer, name:sample.filename,
    size:sample.totalBytes, mime:sample.mime, agent:'fixture',
    cookies:[{
      name:fixtureCookie.name, value:fixtureCookie.value, domain:'portal.test', hostOnly:true,
      path:'/', secure:true, expires:fixtureCookie.expirationDate,
    }],
  });
  const order = ['arm','placing','pause','send-where','asking','send-ready','cookies-read','send-take','held',
    'confirming','send-confirm','confirmed','taken','cancel','erase'];
  for (const [i, event] of order.entries()) {
    assert.ok(f.trace.includes(event));
    if (i > 0) assert.ok(f.trace.indexOf(event) > f.trace.indexOf(order[i - 1]), event);
  }
  assert.deepEqual(f.local['takeover:100'], {
    task:100, stage:'taken', at:start, sites:['portal.test','files.portal.test'],
  });
  assert.deepEqual(f.suggested, [{at:start,args:[inRuleFolder]}]);
  assert.equal(f.items.size, 0);
  assert.equal(await f.busy(), false);
  assert.ok(f.snapshots.length);
  f.assertCopy();
});

test('unavailable app, broken redirects or authentication refusal resume the same browser copy', async () => {
  for (const options of [
    {native:(request, {answer}) => request.type === 'ready' ? answer('none') : undefined},
    {noFile:true}, {login:true, cookies:() => []},
    {native:(request, {answer}) => request.type === 'confirm' ? answer('none') : undefined},
  ]) {
    const f = fixture(options);
    await f.begin(f.item);
    assert.deepEqual(f.suggested[0].args, [inRuleFolder]);
    assert.equal(f.suggested.length, 1);
    assert.ok(f.trace.includes('resume'));
    assert.ok(!f.trace.includes('cancel-attempt'));
    assert.ok(f.types().includes('drop'));
    if (!f.types().includes('take')) assert.equal(f.cookieQueries.length, 0);
    f.assertCopy();
    await f.ended(7);
    assert.equal(adopted(f).length, f.types().includes('take') ? 1 : 0);
    await wait();
    assert.equal(f.alarm(), undefined);
    assert.deepEqual(f.local, {});
  }
});

for (const totalBytes of [0, -1]) {
  test(`unknown total ${totalBytes} is handed over when the app accepts`, async () => {
    const f = fixture({item:{bytesReceived:0, totalBytes}});
    await f.begin(f.item);
    assert.equal(f.accepted.size, 1, 'the app should take the unknown-size download');
    assert.equal(f.items.size, 0);
    assert.equal(f.local['takeover:100'].stage, 'taken');
    assert.equal(f.local['takeover:100'].id, undefined);
    f.assertCopy();
  });

  const fallbacks = [
    {reason:'the app reports it is unavailable', options:{native:(request, {answer}) =>
      request.type === 'ready' ? answer('none') : undefined}, tried:false},
    {reason:'the app declines', options:{noFile:true}, tried:true},
    {reason:'takeover is off', options:{native:(request, {answer}) =>
      request.type === 'ready' ? answer('ok', {takeover:false}) : undefined}, tried:false},
  ];
  for (const {reason, options, tried} of fallbacks) {
    test(`unknown total ${totalBytes} resumes in the browser when ${reason}`, async () => {
      const f = fixture({...options, item:{bytesReceived:0, totalBytes}});
      await f.begin(f.item);
      assert.equal(f.item.paused, false, 'the original browser download should resume');
      assert.ok(f.trace.includes('resume'));
      assert.equal(f.panel(), true);
      if (tried) assert.equal(f.local['takeover:100'].stage, 'finishing');
      else assert.deepEqual(f.local, {});
      assert.equal(f.items.get(f.item.id), f.item);
      complete(f);
      await f.ended(7);
      assert.equal(adopted(f).length, tried ? 1 : 0);
      assert.deepEqual(f.local, {});
      assert.equal(f.accepted.size, 0);
      assert.equal(f.types().includes('take'), tried);
      assert.deepEqual(f.restarts, []);
    });
  }
}

test('worker reboot returns a previously stuck unknown-size placing record to the browser', async () => {
  const f = fixture({saveWindow:true, item:{bytesReceived:0, totalBytes:0}, native:() => null});
  await f.begin(f.item);
  f.item.filename = browserFolder + sample.filename;
  assert.equal(f.local['takeover:100'].stage, 'placing');
  assert.equal(f.item.paused, true);
  assert.equal(f.panel(), false);

  await f.reboot();
  assert.equal(f.item.paused, false, 'startup must resume the old paused browser copy');
  assert.equal(f.panel(), true);
  assert.deepEqual(f.local, {});
  assert.equal(f.alarm(), undefined);
  assert.deepEqual(f.restarts, []);
});

test('disabled, ineligible, paused and unapproved downloads keep the original filename route', async () => {
  for (const options of [
    {setting:false, replySetting:false}, {permissions:false},
    {item:{paused:true}}, {item:{incognito:true}}, {item:{byExtensionId:'self'}},
    {item:{danger:'dangerous'}}, {item:{danger:'file'}}, {item:{danger:'uncommon'}},
    {item:{mime:'Text/HTML; charset=UTF-8'}}, {item:{mime:'application/xhtml+xml'}},
    {item:{mime:'application/x-chrome-extension'}},
    {item:{url:'blob:' + url}}, {item:{url:'data:application/octet-stream,abc'}},
  ]) {
    const f = fixture(options);
    await f.begin(f.item);
    assert.deepEqual(f.types(), ['where']);
    assert.equal(f.cookieQueries.length, 0);
    assert.equal(f.suggested.length, 1);
    assert.deepEqual(f.local, {});
    assert.equal(f.item.paused, options.item?.paused ?? false);
  }
  for (const danger of ['accepted', undefined]) {
    const f = fixture({item:{danger}});
    await f.begin(f.item);
    assert.equal(f.accepted.size, 1);
  }
});

test('unknown toggle only uses the existing where reply, or greets after suggesting', async () => {
  const enabled = fixture({setting:undefined});
  await enabled.begin(enabled.item);
  assert.deepEqual(enabled.types(), ['where','ready','take','confirm']);
  const off = fixture({setting:undefined,replySetting:false});
  await off.begin(off.item);
  assert.deepEqual(off.types(), ['where']);
  assert.deepEqual(off.suggested[0].args, [inRuleFolder]);
  const direct = fixture({setting:undefined,item:{referrer:undefined,finalUrl:url}});
  await direct.begin(direct.item);
  assert.deepEqual(direct.types(), ['hello']);
  assert.equal(direct.suggested.length, 1);
  assert.equal(direct.cookieQueries.length, 0);
});

test('cached off takes over the first eligible download when the existing where reply enables it', async () => {
  const f = fixture({setting:false});
  await f.begin(f.item);
  assert.deepEqual(f.types(), ['where','ready','take','confirm']);
  assert.equal(f.accepted.size, 1);
  assert.deepEqual(f.suggested, [{at:start,args:[inRuleFolder]}]);
});

test('cached off with no filename lookup lets the browser proceed without a native message', async () => {
  const f = fixture({setting:false,item:{referrer:undefined,finalUrl:url}});
  await f.begin(f.item);
  assert.deepEqual(f.types(), []);
  assert.deepEqual(f.cookieQueries, []);
  assert.deepEqual(f.suggested, [{at:start,args:[]}]);
});

test('cached off reuses a timed-out where lookup and suggests once at 800 ms', async () => {
  const f = fixture({
    setting:false,
    native:(msg, {answer}) => msg.type === 'where'
      ? new Promise(resolve => { release = () => resolve(answer('match')); })
      : undefined,
  });
  let release;
  const done = f.begin(f.item);
  await wait();
  await f.tick(800);
  assert.deepEqual(f.suggested, [{at:start + 800,args:[]}]);
  release();
  await done;
  assert.deepEqual(f.types(), ['where']);
  assert.equal(f.suggested.length, 1);
});

test('a failed resume preserves the interruption and never recaptures extension downloads', async () => {
  const f = fixture({noFile:true, resumeFails:true});
  await f.begin(f.item);
  assert.deepEqual(f.restarts, []);
  assert.equal(f.item.state, 'interrupted');
  assert.ok(f.panel() && f.items.has(7));
  assert.equal(adopted(f).length, 0);
  const id = await f.chrome.downloads.download({url});
  await f.begin(f.items.get(id));
  assert.equal(f.types().filter(type => type === 'take').length, 1);
  assert.deepEqual(f.restarts, [url]);
  f.assertCopy();
});

test('lost confirmation retries the same task; simultaneous user clicks have independent tasks', async () => {
  const f = fixture({loseConfirm:true});
  const first = f.begin(f.item);
  await wait();
  await f.tick(2000);
  await first;
  assert.deepEqual(f.native.filter(msg => msg.type === 'confirm').map(msg => msg.task), [100,100]);
  assert.deepEqual([...f.accepted], [100]);
  f.items.set(8, {...sample, id:8, filename:''});
  f.items.set(9, {...sample, id:9, filename:''});
  await Promise.all([f.begin(f.items.get(8)), f.begin(f.items.get(9))]);
  assert.equal(f.accepted.size, 3);
  f.assertCopy();
});

for (const status of ['taken', 'ok', undefined]) {
  test(`two lost confirmations, then drop ${status ?? 'times out'}`, async () => {
    const f = fixture({native:({type, task}, {answer, offers, accepted}) => {
      if (type === 'confirm') {
        if (status === 'taken') accepted.add(task);
        return new Promise(() => {});
      }
      if (type === 'drop') {
        offers.delete(task);
        return status ? answer(status) : new Promise(() => {});
      }
    }});
    const pending = f.begin(f.item);
    await wait();
    await f.tick(2000);
    await f.tick(2000);
    if (!status) {
      await f.tick(2000);
      await f.tick(5000);
    }
    await pending;
    assert.deepEqual(f.types().filter(type => type === 'confirm' || type === 'drop'),
      ['confirm','confirm','drop', ...(!status ? ['drop'] : [])]);
    if (status === 'taken') {
      assert.ok(f.trace.includes('cancel'));
      assert.ok(!f.trace.includes('resume'));
      assert.ok(!f.types().includes('adopt'));
      assert.equal(f.local['takeover:100'].stage, 'taken');
    } else {
      assert.ok(f.trace.includes('resume'));
      assert.ok(!f.trace.includes('cancel-attempt'));
      complete(f);
      await f.ended(7);
      assert.equal(adopted(f).length, 1);
    }
    f.assertCopy();
  });
}

for (const status of ['taken', 'ok', undefined]) {
  test(`a drop retry after two lost confirmations ${status ?? 'times out'}`, async () => {
    const f = fixture({native:({type, task}, {answer, offers, accepted, native}) => {
      if (type === 'confirm') {
        if (status === 'taken' && offers.delete(task)) accepted.add(task);
        return frozen();
      }
      if (type === 'drop') {
        offers.delete(task);
        if (native.filter(msg => msg.type === 'drop').length === 1 || !status) return frozen();
        return new Promise(resolve => delayedReply = () => resolve(answer(status)));
      }
    }});
    let delayedReply;
    const pending = f.begin(f.item);
    await wait();
    for (let i = 0; i < 3; i++) await f.tick(2000);
    assert.deepEqual(f.types().slice(-4), ['confirm','confirm','drop','drop']);
    assert.equal(new Set(f.native.filter(msg => msg.type === 'drop').map(msg => msg.task)).size, 1);
    await f.tick(4999);
    assert.equal(f.item.paused, true);
    assert.ok(!f.trace.includes('resume'));
    assert.ok(!f.trace.includes('cancel-attempt'));
    assert.ok(!f.types().includes('adopt'));
    if (status) delayedReply();
    else await f.tick(1);
    await pending;
    if (status === 'taken') {
      assert.ok(f.trace.includes('cancel'));
      assert.ok(f.trace.includes('erase'));
      assert.ok(!f.items.has(f.item.id));
      assert.ok(!f.trace.includes('resume'));
      assert.ok(!f.types().includes('adopt'));
    } else {
      assert.ok(f.trace.includes('resume'));
      assert.ok(!f.trace.includes('cancel-attempt'));
      assert.ok(!f.types().includes('adopt'));
      complete(f);
      await f.ended(f.item.id);
      assert.equal(adopted(f).length, 1);
    }
    f.assertCopy();
  });
}

for (const step of ['ready', 'take']) {
  test(`a ${step} timeout without a confirmation sends only one drop`, async () => {
    const f = fixture({native:({type}) => type === step || type === 'drop' ? frozen() : undefined});
    const pending = f.begin(f.item);
    await wait();
    await f.tick(step === 'ready' ? 1000 : 7000);
    await f.tick(2000);
    assert.ok(f.trace.includes('resume'));
    await pending;
    assert.ok(!f.types().includes('confirm'));
    assert.equal(f.types().filter(type => type === 'drop').length, 1);
  });
}

test('a late taken reply for a context menu click prevents a new browser download', async () => {
  const f = fixture({native:({type, task}, {answer, offers, accepted}) => {
    if (type === 'confirm') {
      if (offers.delete(task)) accepted.add(task);
      return new Promise(() => {});
    }
    if (type === 'drop') return answer(accepted.has(task) ? 'taken' : 'ok');
  }});
  const pending = f.click({linkUrl:url});
  await wait();
  await f.tick(2000);
  await f.tick(2000);
  await pending;
  assert.deepEqual(f.types(), ['ready','take','confirm','confirm','drop']);
  assert.deepEqual(f.restarts, []);
  assert.equal(f.local['takeover:100'].stage, 'taken');
});

test('worker restarts at each browser and protocol checkpoint without losing both copies', async () => {
  for (const stop of ['arm','placing','pause','send-where','asking','send-ready','cookies-read','send-take','held',
    'confirming','send-confirm','confirmed','taken','cancel','erase']) {
    const f = fixture({stop});
    void f.begin(f.item);
    await wait();
    if (stop === 'pause') assert.equal(await f.busy(), true);
    await f.restart();
    f.assertCopy();
    if (['pause','send-where','confirming','send-confirm','confirmed','taken','cancel','erase'].includes(stop)) {
      assert.deepEqual([...f.accepted], [100], stop);
      assert.equal(f.items.size, 0, stop);
      assert.equal(f.local['takeover:100'].id, undefined, stop);
    } else {
      assert.equal(f.items.size, 1, stop);
      const held = ['asking','send-ready','cookies-read','send-take','held'].includes(stop);
      assert.equal(await f.busy(), held, stop);
      await f.ended(7);
      assert.equal(adopted(f).length, held ? 1 : 0, stop);
      assert.deepEqual(f.local, {}, stop);
    }
    assert.equal(await f.busy(), false, stop);
  }
});

test('a restarted confirmation without a taken reply keeps the original copy', async () => {
  const f = fixture({
    stop:'confirming',
    native:(msg, {answer}) => msg.type === 'confirm' ? answer('none') : undefined,
  });
  void f.begin(f.item);
  await wait();
  await f.restart();
  assert.ok(f.trace.includes('resume'));
  assert.ok(!f.trace.includes('cancel-attempt'));
  assert.equal(f.local['takeover:100'].stage, 'finishing');
  f.assertCopy();
  await f.ended(7);
  assert.equal(adopted(f).length, 1);
  assert.deepEqual(f.local, {});
});

test('a worker restart retries a lost drop before releasing an already accepted download', async () => {
  const f = fixture({stop:'confirmed', native:({type, task}, {answer, accepted, native}) => {
    if (type === 'confirm' && accepted.has(task)) return frozen();
    if (type === 'drop') {
      return native.filter(msg => msg.type === 'drop').length === 1 ? frozen() : answer('taken');
    }
  }});
  void f.begin(f.item);
  await wait();
  assert.deepEqual([...f.accepted], [100]);
  const pending = f.restart();
  await wait();
  await f.tick(2000);
  assert.equal(f.item.paused, true);
  await f.tick(2000);
  await pending;
  assert.deepEqual(f.types().slice(-2), ['drop','drop']);
  assert.ok(!f.items.has(f.item.id));
  assert.ok(!f.trace.includes('resume'));
  assert.ok(!f.types().includes('adopt'));
  f.assertCopy();
});

test('failed browser cleanup retains the acknowledged checkpoint until the alarm retries', async () => {
  const options = {cancelFails:true};
  const f = fixture(options);
  await f.begin(f.item);
  assert.equal(f.local['takeover:100'].stage, 'taken');
  assert.equal(f.local['takeover:100'].id, f.item.id);
  assert.equal(await f.busy(), true);
  assert.ok(f.alarm());
  options.cancelFails = false;
  await f.wake(true);
  assert.equal(f.local['takeover:100'].id, undefined);
  assert.equal(f.native.filter(msg => msg.type === 'confirm').length, 1);
  assert.equal(await f.busy(), false);
  f.assertCopy();
});

test('recovery does not resume unrelated manually paused downloads and does not race a live attempt', async () => {
  const f = fixture({loseConfirm:true});
  f.items.set(8, {...sample, id:8, paused:true});
  const pending = f.begin(f.item);
  await wait();
  assert.equal(f.local['takeover:100'].stage, 'confirming');
  await f.wake();
  assert.deepEqual(f.types(), ['where','ready','take','confirm']);
  assert.equal(f.item.paused, true);
  await f.tick(2000);
  await pending;
  assert.equal(f.items.get(8).paused, true);
  assert.ok(!f.trace.includes('resume'));
});

test('recovery leaves a manually paused download alone when the browser reuses the old ID', async () => {
  for (const stop of ['pause', 'taken']) {
    const f = fixture({stop});
    void f.begin(f.item);
    await wait();
    const unrelated = {...f.item, startTime:new Date(start + 5000).toISOString(), paused:true};
    f.items.set(f.item.id, unrelated);
    await f.restart();
    assert.equal(unrelated.paused, true);
    assert.ok(!f.trace.includes('resume'));
    assert.ok(!f.trace.includes('cancel-attempt'));
    assert.equal(f.local['takeover:100']?.id, undefined);
  }
});

test('slow or malformed answers fall back once within 13 seconds and late answers do not cancel', async () => {
  let acceptLate;
  const f = fixture({
    native:msg => {
      if (msg.type === 'take') {
        return new Promise(resolve => { acceptLate = () => resolve({v:1,status:'held'}); });
      }
    },
  });
  const pending = f.begin(f.item);
  await wait();
  await f.tick(13000);
  await pending;
  acceptLate();
  await wait();
  assert.equal(f.suggested.length, 1);
  assert.ok(f.suggested[0].at <= start + 13000);
  assert.ok(!f.trace.includes('cancel-attempt'));
  f.assertCopy();
  const malformed = fixture({native:msg => msg.type === 'ready' ? {v:2,status:'ok'} : undefined});
  await malformed.begin(malformed.item);
  assert.equal(malformed.cookieQueries.length, 0);
  malformed.assertCopy();
});

test('the filename watchdog fires at 13 seconds even if an API never returns', async () => {
  const f = fixture();
  f.chrome.storage.session.get = frozen;
  void f.begin(f.item);
  await f.tick(12999);
  assert.equal(f.suggested.length, 0);
  await f.tick(1);
  assert.deepEqual(f.suggested, [{at:start+13000, args:[]}]);
  assert.equal(f.cookieQueries.length, 0);
  f.assertCopy();
});

test('only matching partition cookies and eligible Strict cookies are sent', async () => {
  const strict = {...fixtureCookie, name:'strict', sameSite:'strict'};
  const partitioned = (name, site) => ({
    ...fixtureCookie, name, partitionKey:{topLevelSite:new URL('/', 'https://' + site).origin},
  });
  const cookies = query => query.partitionKey ? [
    partitioned('ours','portal.test'), partitioned('unrelated','other.test'),
  ] : [fixtureCookie, strict, partitioned('also-returned-by-default','unrelated.test')];
  const f = fixture({cookies});
  await f.begin(f.item);
  const names = f.native.find(msg => msg.type === 'take').cookies.map(c => c.name).sort();
  assert.deepEqual(names, [fixtureCookie.name,'strict','ours'].sort());
  assert.deepEqual(f.cookieQueries, [
    {url}, {url, partitionKey:{}}, {url:finalUrl}, {url:finalUrl, partitionKey:{}},
  ]);
  for (const referrer of [undefined, new URL('/', 'https://elsewhere.test').href]) {
    const foreign = fixture({cookies, item:{referrer}});
    await foreign.begin(foreign.item);
    assert.deepEqual(foreign.native.find(msg => msg.type === 'take').cookies.map(c => c.name),
      [fixtureCookie.name]);
    if (!referrer) assert.ok(foreign.cookieQueries.every(query => !query.partitionKey));
  }
});

test('the byte limit includes Unicode, Cookie fields, and the native envelope', async () => {
  const f = fixture({cookies:() => [{...fixtureCookie, value:'测'.repeat(20000)}]});
  await f.begin(f.item);
  assert.deepEqual(f.types(), ['where','ready','drop']);
  assert.equal(f.accepted.size, 0);
  f.assertCopy();
});

test('alarm refresh serves only known waiting tasks, expires old rows and stops when empty', async () => {
  const options = {
    native:(msg, {answer}) => msg.type === 'tasks' ? answer('ok', {
      tasks:[{task:77,state:'waiting'}, {task:100,state:'waiting',site:'attacker.test'},
        {task:101,state:'gone'}, {task:100,state:'waiting'}],
    }) : undefined,
  };
  const f = fixture(options);
  const row = {stage:'taken', sites:['portal.test'], at:start};
  f.local['takeover:100'] = {...row, task:100};
  f.local['takeover:101'] = {...row, task:101};
  f.local['takeover:102'] = {...row, task:102, at:start-30*86400000};
  await f.wake(true);
  assert.deepEqual(f.types(), ['tasks','ready','cookies']);
  assert.deepEqual(f.native[0].tasks, [100,101]);
  assert.equal(f.native[2].task, 100);
  assert.deepEqual(f.cookieQueries, [{url:new URL('/', url).href}]);
  assert.deepEqual(Object.keys(f.local), ['takeover:100']);
  assert.ok(f.alarm());
  await f.tick(30*86400000);
  await f.wake(true);
  assert.equal(f.alarm(), undefined);
});

test('taken tasks refresh sign-in with auto takeover off only while waiting and with access', async () => {
  for (const [state, permissions, ready, types] of [
    ['waiting', true, 'ok', ['tasks','ready','cookies']],
    ['working', true, 'ok', ['tasks']],
    ['waiting', false, 'ok', ['tasks']],
    ['waiting', true, 'none', ['tasks','ready']],
  ]) {
    const f = fixture({
      setting:false, replySetting:false, permissions,
      native:(msg, {answer}) => {
        if (msg.type === 'tasks') return answer('ok', {tasks:[{task:100,state}]});
        if (msg.type === 'ready') return answer(ready);
      },
    });
    f.local['takeover:100'] = {task:100, stage:'taken', sites:['portal.test'], at:start};
    await f.wake(true);
    assert.deepEqual(f.types(), types, `${state}, access ${permissions}, ready ${ready}`);
    assert.deepEqual(f.cookieQueries, types.includes('cookies') ? [{url:new URL('/', url).href}] : []);
    if (types.includes('cookies')) assert.equal(f.native[2].task, 100);
  }
});

test('context menu works with auto takeover off and falls back after denied permissions', async () => {
  const menu = {linkUrl:url, srcUrl:finalUrl, pageUrl:referrer};
  const f = fixture({setting:false, replySetting:false, permissions:false});
  await f.click(menu);
  assert.deepEqual(f.types(), ['ready','take','confirm']);
  assert.equal(f.native[1].url, url);
  assert.equal(f.native[1].page, referrer);
  for (const key of ['name','mime','size','final']) assert.ok(!(key in f.native[1]));
  assert.equal(f.accepted.size, 1);
  assert.equal(f.item.paused, false);
  for (const options of [{denied:true}, {noFile:true}]) {
    const fallback = fixture(options);
    await fallback.click({...menu, linkUrl:undefined});
    assert.deepEqual(fallback.restarts, [finalUrl]);
    assert.equal(fallback.item.paused, false);
    if (options.denied) assert.equal(fallback.cookieQueries.length, 0);
  }
});

test('a site left to the browser is never paused, except when the user asks for it', async () => {
  const asked = [];
  const f = fixture({leavesToBrowser:async (item, askAgain) => {
    asked.push(item.url);
    assert.equal((await askAgain()).status, 'ok');
    return true;
  }});
  await f.begin(f.item);
  assert.deepEqual(asked, [url]);
  assert.equal(f.trace.includes('pause'), false);
  assert.deepEqual(f.types(), ['ready','where']);
  assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder]], 'its rule still applies');
  f.assertCopy();

  await f.click({linkUrl:url, pageUrl:referrer});
  const take = f.native.find(({type}) => type === 'take');
  assert.equal(take.asked, true);
  assert.equal(f.accepted.size, 1);
});

test('only the downloads that OrielFolder has are asked for', async () => {
  const f = fixture();
  await f.begin(f.item);
  const [task] = f.accepted;
  assert.equal(f.native.find(({type}) => type === 'take').asked, undefined);
  assert.deepEqual(await f.takenTasks(), [task]);
});

test('the save window opens first; the picked folder and name move with the download', async () => {
  const f = fixture({saveWindow:true, item:{bytesReceived:0, totalBytes:0}});
  await f.begin(f.item);
  assert.equal(f.suggested.length, 1);
  assert.equal(f.item.paused, true);
  assert.equal(f.panel(), false);
  assert.ok(!f.types().includes('take'));
  // It may stay open for minutes, while alarms go on.
  await f.tick(120000);
  const beforeAlarm = [...f.trace];
  await f.wake(true);
  assert.equal(f.item.paused, true);
  assert.equal(f.panel(), false);
  assert.equal(f.local['takeover:100'].stage, 'placing');
  assert.deepEqual(f.trace, beforeAlarm);
  await f.settle(f.item.id, 'D:\\Picked\\renamed.bin');
  const request = f.native.find(msg => msg.type === 'take');
  assert.ok(request, 'the named download should be offered after the save window closes');
  const {name, place} = request;
  assert.deepEqual({name, place}, {name:'renamed.bin', place:'D:\\Picked\\renamed.bin'});
  assert.equal(f.items.size, 0);
  f.assertCopy();
});

test('a slow answer from OrielFolder is not taken for a choice in the save window', async () => {
  const f = fixture({saveWindow:true, native:async (request, {answer}) => {
    if (request.type !== 'where') return undefined;
    await f.tick(500);
    return answer('match', {host:'portal.test', folder:'one/two'});
  }});
  await f.begin(f.item);
  await f.tick(100);
  await f.settle(f.item.id);
  assert.equal(f.native.find(msg => msg.type === 'take').place, undefined);
});

test('the first download after a slow browser start is not taken for a choice in the save window', async () => {
  for (const [ms, isPicked] of [[450, false], [900, true]]) {
    const f = fixture({saveWindow:true});
    await f.begin(f.item);
    await f.tick(ms);
    await f.settle(f.item.id);
    const {place} = f.native.find(msg => msg.type === 'take');
    assert.equal(place !== undefined, isPicked, `${ms} ms`);
  }
});

test('a save window closed without saving leaves nothing behind', async () => {
  const f = fixture({saveWindow:true});
  await f.begin(f.item);
  await f.tick(5000);
  Object.assign(f.item, {state:'interrupted'});
  await f.ended(f.item.id);
  assert.deepEqual(f.local, {});
  assert.deepEqual(f.types(), ['where']);
  assert.equal(f.panel(), true);
  assert.equal(await f.busy(), false);
});

test('a save window survives the worker', async () => {
  const f = fixture({saveWindow:true});
  await f.begin(f.item);
  await f.reboot();
  assert.equal(f.item.paused, true);
  await f.settle(f.item.id, 'D:\\Picked\\renamed.bin');
  assert.equal(f.native.find(msg => msg.type === 'take').place, 'D:\\Picked\\renamed.bin');
  f.assertCopy();
});

test('a refused place, a warning or a file the browser already has stays in the browser', async () => {
  const refused = fixture({saveWindow:true, noFile:true});
  await refused.begin(refused.item);
  await refused.tick(5000);
  await refused.settle(refused.item.id, 'D:\\Picked\\runtime-sample.bin');
  assert.equal(refused.item.paused, false);
  assert.equal(refused.item.filename, 'D:\\Picked\\runtime-sample.bin');
  refused.assertCopy();

  const warned = fixture({saveWindow:true});
  await warned.begin(warned.item);
  warned.item.danger = 'url';
  await warned.settle(warned.item.id);
  assert.ok(!warned.types().includes('take'));
  warned.assertCopy();

  const small = fixture({saveWindow:true});
  await small.begin(small.item);
  small.item.bytesReceived = small.item.totalBytes;
  await small.settle(small.item.id);
  assert.ok(!small.types().includes('take'));
  assert.equal(small.item.paused, false);
  complete(small);
  await small.ended(small.item.id);
  assert.deepEqual(small.local, {});
  assert.equal(adopted(small).length, 1);
  assert.equal(small.items.size, 0);
  small.assertCopy();
});

test('a copy the browser finished meanwhile is kept, and ours is dropped', async () => {
  const f = fixture({native:msg => {
    if (msg.type === 'take') complete(f);
  }});
  await f.begin(f.item);
  assert.ok(!f.types().includes('confirm'));
  assert.ok(f.types().includes('drop'));
  assert.equal(adopted(f).length, 1);
  assert.equal(f.items.size, 0);
  assert.ok(!f.trace.includes('cancel-attempt'));
  f.assertCopy();
});

test('the browser panel is never hidden while the browser keeps another download', async () => {
  const f = fixture({saveWindow:true});
  f.items.set(8, {...sample, id:8});
  await f.begin(f.item);
  assert.equal(f.panel(), true);
  const kept = fixture({saveWindow:true});
  await kept.begin(kept.item);
  assert.equal(kept.panel(), false);
  await kept.begin({...sample, id:9, url:'blob:' + url});
  assert.equal(kept.panel(), true);
  // One download goes back to the browser while the save window of another is still open.
  const pair = fixture({saveWindow:true, noFile:true});
  pair.items.set(8, {...sample, id:8, filename:''});
  await pair.begin(pair.item);
  await pair.begin(pair.items.get(8));
  assert.equal(pair.panel(), false);
  await pair.settle(pair.item.id);
  assert.equal(pair.item.paused, false);
  assert.equal(pair.panel(), true);
});

test('a switch turned off since the last download leaves the next one alone', async () => {
  // The worker still remembers "on". The save window must open for an untouched download.
  const f = fixture({saveWindow:true, replySetting:false});
  await f.begin(f.item);
  assert.deepEqual(f.types(), ['where']);
  assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder]]);
  assert.equal(f.item.paused, false);
  assert.deepEqual(Object.keys(f.local), []);
  assert.equal(f.panel(), true);
  assert.equal(await f.busy(), false);
  await f.settle(f.item.id, 'D:\\Picked\\renamed.bin');
  assert.deepEqual(f.types(), ['where']);
  f.assertCopy();

  // A download without a page has no site to look up.
  const direct = fixture({saveWindow:true, replySetting:false, item:{referrer:'', finalUrl:url}});
  await direct.begin(direct.item);
  assert.deepEqual(direct.types(), ['ready']);
  assert.equal(direct.item.paused, false);

  // No answer is not an "off". `ready` decides later.
  const silent = fixture({saveWindow:true, native:msg => msg.type === 'where' ? null : undefined});
  await silent.begin(silent.item);
  assert.equal(silent.item.paused, true);
  await silent.settle(silent.item.id);
  assert.equal(silent.accepted.size, 1);
});

test('the bubble comes up once a download has moved, and only then', async () => {
  const moved = fixture({saveWindow:true});
  await moved.begin(moved.item);
  assert.equal(moved.announced(), 0, 'the save window is still open');
  await moved.settle(moved.item.id);
  assert.equal(moved.announced(), 1);

  const refused = fixture({noFile:true});
  await refused.begin(refused.item);
  assert.equal(refused.announced(), 0);

  const clicked = fixture();
  await clicked.click({linkUrl:url});
  assert.equal(clicked.announced(), 1);
});

const finishedPath = browserFolder + sample.filename;
const smallFile = {totalBytes:1024, bytesReceived:0};
const adopted = f => f.native.filter(({type}) => type === 'adopt');

for (const [first, retry] of [[100, 200], [200, 100]]) {
  for (const reboot of [false, true]) {
    test(`17c: browser resume keeps task ${first} before retry ${retry}${reboot ? ' after worker restart' : ''}`, async () => {
      const tasks = [first, retry];
      const f = fixture({item:{totalBytes:3000000}, nextTask:() => tasks.shift()});
      await f.begin(f.item);
      const original = copy(f.local);
      assert.equal(original[`takeover:${first}`].stage, 'finishing');
      assert.equal(original[`takeover:${first}`].since, start);
      if (reboot) await f.reboot();

      // The browser resumes its own interrupted request and asks again for its filename.
      f.item.bytesReceived = 2000000;
      await f.begin(f.item);
      const afterFilename = copy(f.local);
      await f.placed(7);
      const paused = f.item.paused;
      if (!paused) {
        complete(f, {fileSize:3000000});
        await f.ended(7);
      }
      await f.wake(true);

      assert.deepEqual({paused, adopted:adopted(f).map(({task}) => task), erased:!f.items.has(7)},
        {paused:false, adopted:[first], erased:true});
      assert.equal(f.trace.filter(step => step === 'pause').length, 1);
      assert.equal(f.trace.filter(step => step === 'resume').length, 1);
      assert.deepEqual(afterFilename, original);
      assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder], [inRuleFolder]]);
      assert.deepEqual(f.local, {});
    });
  }
}

test('17c: a repeated filename while the save window is open preserves the picked path', async () => {
  const f = fixture({saveWindow:true});
  await f.begin(f.item);
  const original = copy(f.local);
  await f.tick(1000);
  await f.begin(f.item);
  assert.deepEqual(f.local, original);
  assert.equal(f.trace.filter(step => step === 'pause').length, 1);
  const picked = 'D:\\Picked\\custom.bin';
  await f.settle(7, picked);
  assert.deepEqual(f.native.filter(({type}) => type === 'take').map(({task, place}) => [task, place]),
    [[100, picked]]);
  assert.deepEqual([...f.accepted], [100]);
});

test('17c: simultaneous filename callbacks journal and pause the download once', async () => {
  const f = fixture({saveWindow:true});
  await Promise.all([f.begin(f.item), f.begin(f.item)]);
  assert.equal(f.trace.filter(step => step === 'placing').length, 1);
  assert.equal(f.trace.filter(step => step === 'pause').length, 1);
  assert.deepEqual(Object.keys(f.local), ['takeover:100']);
  assert.deepEqual(f.suggested.map(({args}) => args), [[inRuleFolder], [inRuleFolder]]);
  await f.settle(7);
  assert.deepEqual([...f.accepted], [100]);
});

test('17c: a filename callback delayed before hold rechecks the saved browser finish', async () => {
  let checks = 0;
  let allowSecond;
  const f = fixture({item:smallFile, leavesToBrowser:() => {
    if (++checks === 2) return new Promise(resolve => { allowSecond = resolve; });
    return false;
  }});
  const first = f.begin(f.item);
  const second = f.begin(f.item);
  await first;
  assert.equal(f.local['takeover:100'].stage, 'finishing');
  assert.equal(f.item.paused, false);
  allowSecond(false);
  await second;
  assert.deepEqual(Object.keys(f.local), ['takeover:100']);
  assert.equal(f.trace.filter(step => step === 'pause').length, 1);
});

test('17c: the user can pause a browser finish without it resuming on file naming or recovery', async () => {
  const f = fixture({item:smallFile});
  await f.begin(f.item);
  const original = copy(f.local);
  f.item.paused = true;
  await f.begin(f.item);
  await f.reboot();
  await f.wake(true);
  assert.equal(f.item.paused, true);
  assert.equal(f.trace.filter(step => step === 'resume').length, 1);
  assert.deepEqual(f.local, original);
  assert.deepEqual(adopted(f), []);
});

test('17c: a reused ID with a different start time transfers as a new download', async () => {
  const f = fixture({item:smallFile});
  await f.begin(f.item);
  const replacement = {...sample, startTime:new Date(start + 1000).toISOString(), filename:''};
  f.items.set(7, replacement);
  await f.begin(replacement);
  assert.deepEqual([...f.accepted], [101]);
  assert.equal(f.trace.filter(step => step === 'pause').length, 2);
  assert.equal(f.items.has(7), false);
  assert.deepEqual(adopted(f), []);
  await f.wake(true);
  assert.deepEqual(Object.keys(f.local), ['takeover:101']);
});

for (const totalBytes of [0, sample.totalBytes]) {
  test('arrival before placement protects a paused download of size ' + totalBytes, async () => {
    const f = fixture({item:{totalBytes}, saveWindow:true});
    await f.begin(f.item);
    f.network('onCompleted', {url:finalUrl});
    await f.settle(7);
    assert.deepEqual(f.types(), ['where','ready']);
    assert.ok(!f.item.paused && !f.trace.includes('cancel-attempt'));
    complete(f);
    await f.ended(7);
    await f.ended(7);
    assert.equal(adopted(f).length, 1);
  });
}

test('arrival during take drops the hold before confirm and adopts only after completion', async () => {
  let reply;
  const f = fixture({item:{totalBytes:0}, native:({type}) => {
    if (type === 'take') return new Promise(resolve => { reply = resolve; });
  }});
  const pending = f.begin(f.item);
  await wait();
  f.network('onCompleted', {url:finalUrl});
  reply();
  await pending;
  assert.deepEqual(f.types(), ['where','ready','take','drop']);
  assert.ok(!f.item.paused && !f.trace.includes('cancel-attempt'));
  complete(f);
  await f.ended(7);
  assert.equal(adopted(f).length, 1);
});

test('an arrival during confirmation leaves the accepted handover in charge', async () => {
  let reply;
  const f = fixture({item:{totalBytes:0}, native:({type}) => {
    if (type === 'confirm') return new Promise(resolve => { reply = resolve; });
  }});
  const pending = f.begin(f.item);
  await wait();
  f.network('onCompleted', {url:finalUrl});
  reply();
  await pending;
  assert.equal(f.accepted.size, 1);
  assert.ok(f.trace.includes('cancel'));
  assert.equal(adopted(f).length, 0);
  assert.ok(!f.types().includes('drop'));
});

test('without a final arrival an unknown size still transfers, including after restart', async () => {
  for (const reboot of [false,true]) {
    const f = fixture({item:{totalBytes:0}});
    if (reboot) {
      f.network('onCompleted', {url:finalUrl});
      await f.reboot();
    }
    f.network('onCompleted', {url});
    await f.begin(f.item);
    assert.deepEqual(f.types(), ['where','ready','take','confirm']);
    assert.ok(f.trace.includes('cancel'));
  }
});

test('one arrival protects both clicks at the same address until 30 seconds', async () => {
  const f = fixture({item:{totalBytes:0, finalUrl:''}});
  f.network('onCompleted', {url});
  for (const [id, delay] of [[7,0],[8,29999],[9,1]]) {
    await f.tick(delay);
    const item = {...f.item, id, filename:'', paused:false};
    f.items.set(id, item);
    await f.begin(item);
    assert.equal(f.trace.includes('cancel-attempt'), id === 9);
    if (id !== 9) assert.equal(f.local['takeover:' + (id + 93)].stage, 'finishing');
  }
});

test('arrival cache evicts only the oldest of 201 addresses', async () => {
  for (const index of [0,1,200]) {
    const f = fixture({item:{totalBytes:0, finalUrl:finalUrl + index}});
    for (let i = 0; i <= 200; i++) f.network('onCompleted', {url:finalUrl + i});
    await f.begin(f.item);
    assert.equal(f.trace.includes('cancel-attempt'), index === 0);
  }
});

for (const path of ['placing','handover','recovery']) {
  test('ready timeout still adopts after browser completion during ' + path, async () => {
    let late;
    const f = fixture({item:path === 'placing' ? smallFile : {totalBytes:0},
      stop:path === 'recovery' ? 'asking' : undefined,
      native:({type},{answer}) => {
        if (type === 'ready') return new Promise(resolve => { late = () => resolve(answer('ok')); });
      }});
    let pending = f.begin(f.item);
    await wait();
    if (path === 'recovery') {
      pending = f.restart();
      await wait();
    }
    await f.tick(1000);
    await pending;
    assert.equal(typeof late, 'function');
    late();
    await wait();
    assert.ok(!f.item.paused && !f.types().includes('take'));
    assert.equal(f.cookieQueries.length, 0);
    assert.equal(adopted(f).length, 0);
    complete(f);
    await f.ended(7);
    assert.equal(adopted(f).length, 1);
    assert.equal(await f.busy(), false);
  });
}

test('ready refusal, disabled takeover or lost permission leaves the download alone', async () => {
  for (const totalBytes of [0,1024]) {
    for (const reason of ['none','off','permission']) {
      const f = fixture({item:{totalBytes}, saveWindow:true, native:({type},{answer}) => {
        if (type !== 'ready') return;
        if (reason === 'permission') return null;
        return reason === 'off' ? answer('ok', {takeover:false}) : answer('none');
      }});
      await f.begin(f.item);
      if (reason === 'permission') f.chrome.permissions.contains = async () => false;
      await f.settle(7);
      assert.ok(!f.types().includes('take'), reason);
      assert.equal(await f.busy(), false);
      complete(f);
      await f.ended(7);
      assert.ok(!f.types().includes('take') && !adopted(f).length && f.items.has(7));
      assert.equal(f.announced(), 0);
    }
  }
});

test('unreachable host exhausts short retries silently and keeps the file and history', async () => {
  const f = fixture({item:{totalBytes:0}, native:() => null});
  await f.begin(f.item);
  complete(f, {exists:true});
  await f.ended(7);
  await f.tick(14000);
  await f.wake(true);
  assert.equal(adopted(f).length, 4);
  assert.equal(f.announced(), 0);
  assert.equal(await f.busy(), false);
  assert.equal(f.alarm(), undefined);
  assert.ok(f.panel() && f.items.get(7)?.exists && f.item.state === 'complete');
  assert.ok(!f.trace.includes('cancel-attempt') && !f.trace.includes('erase'));
  assert.deepEqual(f.restarts, []);
});

for (const extra of [0, 1]) {
  test('remaining 4 MiB plus ' + extra + ' bytes decides whether to hand over', async () => {
    const f = fixture({item:{totalBytes:4194304 + 99 + extra, bytesReceived:99}});
    await f.begin(f.item);
    assert.equal(f.types().includes('take'), !!extra);
    assert.equal(f.trace.includes('cancel'), !!extra);
    assert.equal(f.trace.includes('resume'), !extra);
    assert.equal(f.local['takeover:100'].stage, extra ? 'taken' : 'finishing');
  });
}

test('completion during panel display is handled without waiting for an alarm', async () => {
  const f = fixture({item:smallFile});
  await f.begin(f.item);
  let release;
  f.chrome.downloads.setUiOptions = async () => {
    if (!release) await new Promise(resolve => { release = resolve; });
  };
  await f.tick(1000);
  complete(f);
  await f.ended(7);
  release();
  await wait();
  assert.equal(adopted(f).length, 1);
  assert.equal(f.items.size, 0);
});

test('completion while placed awaits adoption rechecks the report without adopting twice', async () => {
  let accept, checks = 0;
  const f = fixture({saveWindow:true, reportPending:async () => ++checks === 1,
    native:({type},{answer}) => {
      if (type === 'adopt') return new Promise(resolve => { accept = () => resolve(answer('adopted')); });
    }});
  await f.begin(f.item);
  complete(f, {filename:finishedPath});
  const placing = f.placed(7);
  await wait();
  await f.ended(7);
  accept();
  await placing;
  await wait();
  assert.equal(adopted(f).length, 1);
  assert.equal(f.items.size, 0);
});

test('repeated busy alarms give up at ten minutes even between alarm ticks', async () => {
  const f = fixture({item:smallFile, native:({type},{answer}) => type === 'adopt' ? answer('busy') : undefined});
  await f.begin(f.item);
  complete(f);
  await f.ended(7);
  await f.tick(599999);
  assert.equal(await f.busy(), true);
  await f.tick(1);
  assert.equal(await f.busy(), false);
  assert.ok(f.items.has(7));
  assert.equal(told(f).length, 1);
});

test('a failed resume can leave a paused download visible for manual recovery', async () => {
  const f = fixture({item:smallFile});
  f.chrome.downloads.resume = async () => { throw Error(); };
  await f.begin(f.item);
  assert.ok(f.item.paused && f.panel() && f.items.has(7));
  assert.deepEqual(f.restarts, []);
  complete(f);
  await f.ended(7);
  assert.equal(adopted(f).length, 1);
});

test('an early cancellation can happen before suggest with the panel visible', async () => {
  for (const [delay, bytesReceived, submission] of [[0,0],[150,0],[151,0],[0,1],[0,0,form]]) {
    let release;
    const f = fixture({item:{totalBytes:-1}, takeForm:() => submission,
      native:({type}) => {
        if (type === 'where' && f.trace.includes('cancel')) return new Promise(resolve => { release = resolve; });
      }});
    await f.begin(f.item);
    assert.ok(f.trace.includes('cancel'));
    f.items.set(8, {...sample, id:8, filename:'', bytesReceived});
    f.items.set(9, {...sample, id:9});
    const naming = f.begin(f.items.get(8));
    await wait();
    await f.tick(delay);
    assert.equal(f.suggested.length, 1);
    assert.equal(f.panel(), true);
    Object.assign(f.items.get(8), {state:'interrupted',error:'USER_CANCELED'});
    await f.ended(8);
    release(null);
    await naming;
    await f.ended(8);
    assert.deepEqual(f.restarts, []);
  }
});

test('slow Save As stays visible until adoption and erasure waits for its reply', async () => {
  let accept;
  const f = fixture({saveWindow:true, item:smallFile, native:(msg,{answer}) => {
    if (msg.type === 'adopt') return new Promise(resolve => { accept = () => resolve(answer('adopted')); });
  }});
  await f.begin(f.item);
  const path = 'D:\\Picked\\chosen.bin';
  await f.settle(7, path);
  assert.equal(f.panel(), false);
  await f.tick(999);
  assert.equal(f.panel(), false);
  await f.tick(1);
  assert.equal(f.panel(), true);
  assert.equal(await f.busy(), true);
  complete(f, {fileSize:1024});
  const pending = f.ended(7);
  await wait();
  assert.deepEqual(adopted(f), [{type:'adopt', task:100, url, final:finalUrl, page:referrer, path, size:1024}]);
  assert.ok(f.items.has(7));
  assert.ok(!JSON.stringify(f.local).includes('chosen'));
  accept();
  await pending;
  assert.ok(!f.items.has(7));
  assert.equal(f.announced(), 1);
  assert.equal(await f.busy(), false);
});

for (const status of ['busy','none',null]) {
  test('limited adoption retries for ' + status, async () => {
    const f = fixture({item:smallFile, native:(msg,{answer}) =>
      msg.type === 'adopt' ? status && answer(status) : undefined});
    await f.begin(f.item);
    complete(f);
    await f.ended(7);
    for (const [i, delay] of [1000,3000,10000].entries()) {
      await f.tick(delay - 1);
      assert.equal(adopted(f).length, i + 1);
      await f.tick(1);
      assert.equal(adopted(f).length, i + 2);
    }
    if (status === 'busy') {
      assert.equal(await f.busy(), true);
      await f.tick(46000);
      await f.wake(true);
      assert.equal(adopted(f).length, 5);
      await f.tick(540000);
      await f.wake(true);
    }
    assert.equal(told(f).length, 1);
    assert.equal(f.native.find(msg => msg.type === 'kept').task, 100);
    assert.equal(await f.busy(), false);
    assert.ok(f.items.has(7));
    assert.deepEqual(f.local, {});
    await f.wake(true);
    await f.ended(7);
    assert.equal(told(f).length, 1);
    assert.equal(adopted(f).length, status === 'busy' ? 5 : 4);
  });
}

for (const error of ['NETWORK_FAILED','USER_CANCELED']) {
  test('finishing stops on ' + error + ' without another request', async () => {
    const f = fixture({item:smallFile});
    await f.begin(f.item);
    Object.assign(f.item, {state:'interrupted', error});
    await f.ended(7);
    assert.ok(f.panel() && f.items.has(7));
    assert.deepEqual([adopted(f),f.restarts,f.local], [[],[],{}]);
  });
}

test('only eligible held downloads are adopted after failure or timeout', async () => {
  for (const failure of ['take','confirm','timeout','unavailable','off','permission','site','danger']) {
    const f = fixture({
      permissions:failure !== 'permission', replySetting:failure !== 'off',
      leavesToBrowser:async () => failure === 'site',
      native:({type},{answer}) => {
        if (failure === type) return answer('none');
        if (failure === 'timeout' && type === 'take') return frozen();
        if (failure === 'unavailable' && type === 'ready') return answer('none');
      },
      saveWindow:true,
    });
    await f.begin(f.item);
    if (failure === 'danger') f.item.danger = 'url';
    const placed = f.settle(7);
    await wait();
    await f.tick(7000);
    await placed;
    complete(f);
    await f.ended(7);
    assert.equal(adopted(f).length, ['take','confirm','timeout'].includes(failure) ? 1 : 0, failure);
    assert.deepEqual(f.restarts, []);
  }
});

test('finishing, adoption, lost reply and cleanup survive worker shutdown', async () => {
  for (const stop of ['finishing','resume','adopting','send-adopt','adopted','erase']) {
    const f = fixture({stop, item:smallFile});
    void f.begin(f.item);
    await wait();
    if (!['finishing','resume'].includes(stop)) {
      complete(f);
      void f.ended(7);
      await wait();
    }
    await f.restart();
    if (f.item.state === 'in_progress') {
      assert.equal(f.item.paused, false);
      complete(f);
      await f.ended(7);
    }
    await f.wake(true);
    assert.deepEqual([...new Set(adopted(f).map(msg => msg.task))], [100], stop);
    assert.equal(f.items.size, 0, stop);
    assert.equal(await f.busy(), false);
  }
});

test('a retry after restart respects the delay and a reused ID', async () => {
  const f = fixture({item:smallFile, native:({type},{answer}) => type === 'adopt' ? answer('busy') : undefined});
  await f.begin(f.item);
  complete(f);
  await f.ended(7);
  await f.tick(500);
  await f.reboot();
  assert.equal(adopted(f).length, 1);
  f.item.startTime = new Date(start + 20).toISOString();
  await f.tick(500);
  await f.wake(true);
  assert.ok(f.items.has(7));
  assert.equal(adopted(f).length, 1);
  assert.equal(await f.busy(), false);
});
const told = f => f.native.filter(request => request.type === 'kept')
  .map(({how, path, size}) => ({how, path, size}));

// The browser writes the last byte of a download that it kept.
function complete(f, fields) {
  Object.assign(f.items.get(f.item.id), {
    state:'complete', paused:false, fileSize:sample.totalBytes, endTime:new Date(start).toISOString(), ...fields,
  });
}

test('a fully received download resumes before the next alarm and remains tracked', async () => {
  const f = fixture({item:{bytesReceived:sample.totalBytes}});
  await f.begin(f.item);
  assert.equal(f.item.paused, false);
  assert.equal(f.local['takeover:100'].stage, 'finishing');
  assert.deepEqual(f.types(), ['where','ready']);
  await f.tick(1000);
  await f.wake(true);
  assert.equal(f.panel(), true);
  assert.equal(f.trace.filter(step => step === 'resume').length, 1);
  complete(f);
  await f.ended(7);
  assert.deepEqual(f.local, {});
  assert.equal(f.alarm(), undefined);
  assert.deepEqual(f.types(), ['where','ready','adopt']);
  assert.deepEqual(f.restarts, []);
});

function assertAnnouncedOnce(f) {
  assert.deepEqual(told(f), []);
  assert.deepEqual(adopted(f).map(({path,size}) => ({path,size})), [{path:finishedPath, size:sample.totalBytes}]);
  assert.equal(f.announced(), 1);
}

test('a file that was complete before it could move is announced once', async () => {
  const f = fixture({item:{bytesReceived:sample.totalBytes}});
  await f.begin(f.item);
  assert.deepEqual(told(f), []);
  complete(f);
  await Promise.all([f.ended(f.item.id), f.placed(f.item.id)]);
  await f.ended(f.item.id);
  assertAnnouncedOnce(f);
  await wait();
  assert.equal(f.announced(), 1);
  assert.deepEqual(f.local, {});
  const afterCompletion = [...f.trace];
  await f.wake(true);
  assert.deepEqual(f.trace, afterCompletion);
  f.assertCopy();
});

test('a file that ends while the place is being asked for is announced once', async () => {
  const f = fixture({saveWindow:true});
  await f.begin(f.item);
  complete(f, {filename:finishedPath});
  await f.placed(f.item.id);
  await f.ended(f.item.id);
  assertAnnouncedOnce(f);
});

test('a file that ends during the handover is announced and not downloaded again', async () => {
  const f = fixture({native:(request, {answer}) => {
    if (request.type !== 'take') return;
    complete(f);
    return answer('held');
  }});
  await f.begin(f.item);
  await f.ended(f.item.id);
  assertAnnouncedOnce(f);
  assert.equal(f.accepted.size, 0);
  assert.deepEqual(f.restarts, []);
});

test('nothing is announced for a cancelled, removed or old file', async () => {
  for (const fields of [
    {state:'interrupted'}, {exists:false}, {endTime:new Date(start - 60000).toISOString()},
  ]) {
    const f = fixture({item:{bytesReceived:sample.totalBytes}});
    await f.begin(f.item);
    complete(f, fields);
    await f.ended(f.item.id);
    assert.deepEqual(told(f), []);
    assert.equal(adopted(f).length, 0);
    assert.equal(f.announced(), 0);
  }
});

test('the bubble does not come up for a file that OrielFolder has not heard of', async () => {
  const f = fixture({
    item:{bytesReceived:sample.totalBytes},
    native:(request, {answer}) => ['adopt','kept'].includes(request.type) ? answer('none') : undefined,
  });
  await f.begin(f.item);
  complete(f);
  await f.ended(f.item.id);
  await f.tick(14000);
  assert.equal(adopted(f).length, 4);
  assert.equal(told(f).length, 1);
  assert.equal(f.announced(), 0);
});

// Saving a file into the folder where it already is: the browser gives up without a word.
const localFile = {url:'file:///D:/My%20files/runtime%23sample.bin', finalUrl:'', referrer:''};
const cancelled = {state:'interrupted', error:'USER_CANCELED'};

test('a local file that is already in the folder is announced', async () => {
  const f = fixture({item:localFile, saveWindow:true});
  await f.begin(f.item);
  Object.assign(f.items.get(f.item.id), cancelled);
  await f.ended(f.item.id);
  await f.ended(f.item.id);
  assert.deepEqual(told(f), [{how:'already', path:'D:\\My files\\runtime#sample.bin', size:undefined}]);
  assert.deepEqual(f.local, {});

  // An answer that takes long is not a save window that was open for long.
  const slow = fixture({item:localFile, saveWindow:true, native:async (request, {answer}) => {
    if (request.type !== 'where') return undefined;
    await slow.tick(500);
    return answer('none');
  }});
  slow.item.referrer = referrer;
  await slow.begin(slow.item);
  assert.ok(slow.suggested[0].at >= start + 500);
  Object.assign(slow.items.get(slow.item.id), cancelled);
  await slow.ended(slow.item.id);
  assert.equal(told(slow).length, 1);
});

test('a local file is not announced without the switch, after a save window, on errors or from a server', async () => {
  for (const {options, item, ms = 0, end = cancelled} of [
    {options:{setting:false}}, {options:{setting:undefined}}, {ms:700}, {end:{state:'complete'}},
    {end:{state:'interrupted', error:'FILE_ACCESS_DENIED'}}, {item:{url:'file://server/D:/sample.bin'}},
    {item:{url:'file:///home/sample.bin'}},
  ]) {
    const f = fixture({item:{...localFile, ...item}, saveWindow:true, ...options});
    await f.begin(f.item);
    await f.tick(ms);
    Object.assign(f.items.get(f.item.id), end);
    await f.ended(f.item.id);
    assert.deepEqual(told(f), []);
  }
});
