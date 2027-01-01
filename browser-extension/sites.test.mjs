import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createSites} from './sites.mjs';

const settle = async () => { for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve)); };
const from = (page, url = 'https://cdn.test/a.zip') => ({referrer:page, url, finalUrl:url});
const never = () => assert.fail('OrielFolder was asked without need');

// `links` are the unfinished downloads in OrielFolder, `fate` is what becomes of them in the browser.
function fixture({session = {}, excluded = [], links = [], fate = {}, isConnected = true} = {}) {
  const log = [];
  const items = new Map();
  let lastId = 0;
  let time = 0;
  const api = {
    storage:{session:{
      get:async () => structuredClone(session),
      set:async values => { Object.assign(session, structuredClone(values)); },
    }},
    downloads:{
      async download({url}) {
        const id = ++lastId;
        items.set(id, {id, state:'in_progress', filename:'', bytesReceived:0});
        log.push('browser starts ' + url);
        return id;
      },
      async search({id}) {
        const item = items.get(id);
        if (item) Object.assign(item, fate);
        return item ? [{...item}] : [];
      },
      async cancel(id) { log.push('browser cancels ' + id); },
      async removeFile(id) { log.push('browser deletes ' + id); },
      async erase({id}) { items.delete(id); log.push('browser forgets ' + id); },
    },
  };
  const sites = createSites(api, {
    takenTasks:async () => [5, 6], now:() => time,
    clock:{setTimeout(run, delay) { time += delay; setImmediate(run); }},
    async send({type, ...message}) {
      if (!isConnected) return {status:'none'};
      if (type === 'exclude') {
        excluded = excluded.filter(site => site !== message.host);
        if (message.excluded) excluded.push(message.host);
      }
      if (type === 'act') log.push(`${message.action} ${message.id}`);
      if (type === 'links') assert.deepEqual(message.tasks, [5, 6]);
      sites.learn(excluded);
      return {status:'ok', ...(type === 'links' && {tasks:links})};
    },
  });
  sites.learn(excluded);
  return {sites, session, log, allowInSettings:() => { excluded = []; }, learn:() => sites.learn(excluded)};
}

test('a paused site covers its subdomains, wherever its name shows up, and nothing else', async () => {
  const {sites} = fixture({excluded:['portal.test']});
  const again = async () => {};
  for (const [item, expected] of [
    [from('https://www.portal.test/list'), true],
    [from('https://files.portal.test/list'), true],
    [from('https://other.test/', 'https://portal.test/a'), true],
    [{url:'https://other.test/a', finalUrl:'https://cdn.portal.test/a'}, true],
    [from('https://myportal.test/'), false],
    [from(''), false],
  ]) assert.equal(await sites.leavesToBrowser(item, expected ? again : never), expected, JSON.stringify(item));
});

test('a site that was allowed again in the settings is taken over at once', async () => {
  const run = fixture({excluded:['portal.test']});
  run.allowInSettings();
  assert.equal(await run.sites.leavesToBrowser(from('https://portal.test/'), async () => run.learn()), false);
  assert.equal(await run.sites.pausedFor('portal.test'), undefined);
});

test('without a running download the next one, and only that one, stays with the browser', async () => {
  const run = fixture();
  assert.deepEqual(await run.sites.pause('portal.test', false), {status:'ok', paused:'once', clickAgain:false});
  assert.deepEqual(run.session.skipOnce, ['portal.test']);
  assert.equal(await run.sites.leavesToBrowser(from('https://other.test/'), never), false);
  // The worker may sleep until then.
  const woken = fixture({session:run.session});
  const both = [1, 2].map(() => woken.sites.leavesToBrowser(from('https://portal.test/'), never));
  assert.deepEqual(await Promise.all(both), [true, false]);
  assert.deepEqual(run.session.skipOnce, []);
});

test('a running download is cancelled only after the browser receives it', async () => {
  const links = [{task:5, url:'https://portal.test/a'}];
  const run = fixture({links, fate:{filename:'D:\\a', bytesReceived:1}});
  assert.deepEqual(await run.sites.pause('portal.test', false), {status:'ok', paused:undefined, clickAgain:false});
  await settle();
  assert.deepEqual(run.log, ['browser starts https://portal.test/a', 'cancel 5']);
  assert.equal(JSON.stringify(run.session).includes('/a'), false);

  for (const [name, fate, cleanup] of [
    ['refused', {state:'interrupted'}, []],
    ['a login page', {mime:'text/html; charset=utf-8', filename:'D:\\a', bytesReceived:1}, ['browser cancels 1']],
    ['a short login page', {mime:'text/html', filename:'D:\\a', state:'complete'}, ['browser deletes 1']],
  ]) {
    const kept = fixture({links, fate});
    await kept.sites.pause('portal.test', true);
    await settle();
    assert.deepEqual(kept.log, ['browser starts https://portal.test/a', ...cleanup, 'browser forgets 1'], name);
  }
});

test('OrielFolder keeps its copy while the save window of the browser is open', async () => {
  const fate = {bytesReceived:900};
  const run = fixture({links:[{task:5, url:'https://portal.test/a'}], fate});
  await run.sites.pause('portal.test', false);
  await settle();
  assert.deepEqual(run.log, ['browser starts https://portal.test/a']);
  fate.filename = 'D:\\a';
  await settle();
  assert.equal(run.log.at(-1), 'cancel 5');
});

test('a form goes on in OrielFolder, and the next click goes to the browser', async () => {
  const run = fixture({links:[{task:5, url:null}]});
  assert.deepEqual(await run.sites.pause('portal.test', false), {status:'ok', paused:'once', clickAgain:true});
  await settle();
  assert.deepEqual(run.log, []);

  const both = fixture({links:[{task:5, url:null}, {task:6, url:'https://portal.test/a'}]});
  assert.deepEqual(await both.sites.pause('portal.test', false), {status:'ok', paused:'once', clickAgain:true});
});

test('a permanent pause needs OrielFolder, and both kinds end with one click', async () => {
  const offline = fixture({isConnected:false});
  assert.equal((await offline.sites.pause('portal.test', true)).status, 'none');
  assert.equal(await offline.sites.pausedFor('portal.test'), undefined);

  const run = fixture();
  assert.equal((await run.sites.pause('portal.test', true)).paused, 'always');
  assert.equal(run.session.skipOnce, undefined);
  assert.deepEqual(await run.sites.resume('portal.test'), {status:'ok', paused:undefined});
  await run.sites.pause('portal.test', false);
  assert.deepEqual(await run.sites.resume('portal.test'), {status:'ok', paused:undefined});
  assert.equal(await run.sites.leavesToBrowser(from('https://portal.test/'), never), false);
});
