// node --test browser-extension (not included in the installed extension)
const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const crypto = require('node:crypto');
const { hostname, determine, retryList, completion, report, replay, shouldReload } = require('./logic.mjs');
require('./takeover.test.mjs');
require('./bubble.test.mjs');
require('./popup.test.mjs');
require('./dev.test.mjs');
require('./sites.test.mjs');
require('./worker.test.mjs');

const marker = 'Probe4a' + 'Private';
const item = {
  id: 7, startTime: new Date().toISOString(), filename: 'x.zip',
  url: 'https:' + '//portal.test/' + marker + '?' + marker,
  finalUrl: 'https:' + '//files.test/' + marker,
  referrer: 'blob:https:' + '//ref.test/' + marker,
};
const match = {v:1, status:'match', host:'portal.test', folder:'one/two'};
const record = {id:7, host:'portal.test', start:Date.parse(item.startTime)};

async function run(send, download = item) {
  const trace = [];
  const calls = [];
  await determine(download, (...args) => calls.push(args), async request => {
    trace.push(request);
    return send(request);
  }, async row => trace.push(row));
  assert.equal(calls.length, 1);
  assert.ok(!JSON.stringify(trace).includes(marker));
  return {args:calls[0], trace};
}

test('missing, malformed, unmatched and late replies always fall back once', async t => {
  for (const value of [null, {}, 'bad', {status:'none'}, {...match, v:2},
    {...match, host:'other.test'}, {...match, status:'none'}]) {
    assert.deepEqual((await run(() => value)).args, []);
  }
  assert.deepEqual((await run(() => {throw Error()})).args, []);
  t.mock.timers.enable({apis:['setTimeout']});
  let finish;
  const promise = run(() => new Promise(resolve => { finish = resolve }));
  t.mock.timers.tick(800);
  const result = await promise;
  finish(match);
  await Promise.resolve();
  assert.deepEqual(result.args, []);
  assert.equal(result.trace.length, 1);
});

test('only validated relative folders and single filenames', async () => {
  for (const folder of ['../x', 'x/..', 'x/./y', 'C:/a', '/abs', 'x\\y', 'x:y', 'x//a',
    'x./y', 'x /y', 'con.txt', 'a\nb', 1, null]) {
    assert.deepEqual((await run(() => ({...match, folder}))).args, []);
  }
  assert.deepEqual((await run(() => match,{...item,filename:'../x'})).args, []);
});

test('URL canary absent from both messages and persisted fields', async () => {
  assert.equal(hostname('chrome:' + '//settings'), '');
  const {args,trace} = await run(() => match);
  assert.deepEqual(args, [{filename:'one/two/x.zip', conflictAction:'uniquify'}]);
  assert.deepEqual(trace, [{type:'where', referrer:'ref.test', initial:'portal.test', final:'files.test'}, record]);
  const done = completion(record, {...item,state:'complete',fileSize:8,endTime:item.startTime});
  assert.deepEqual(done, {type:'done',host:record.host,start:record.start,end:record.start,path:'x.zip',size:8});
  assert.ok(!JSON.stringify([retryList(trace.slice(1), Date.now()),done]).includes(marker));
  assert.equal(completion(record, {...item,state:'interrupted'}), null);
  assert.equal(completion(record, undefined), null);
  assert.equal((await run(() => ({v:1,status:'none'}))).trace.length, 1);
});

test('retry bounded by age, id and count, rejects recycled ids', () => {
  const rows = Array.from({length:210}, (_,i) => ({...record,id:i}));
  assert.equal(retryList([...rows, record], Date.now()).length, 200);
  assert.deepEqual(retryList(rows, record.start+7*86400000+1), []);
  assert.equal(completion(record, {...item,state:'complete',startTime:new Date(0).toISOString()}), null);
});

test('worker restart re-queries paths, drops erased ids and keeps only failed rows', async () => {
  const rows = [record, {...record,id:8}, {...record,id:9}];
  const sent = [];
  const lookup = async id => id === 8 ? undefined : {...item, id, state:'complete',
    endTime:item.startTime, filename:'saved-'+id, fileSize:3};
  const send = async message => {
    sent.push(message);
    return {status:message.path === 'saved-7' ? 'refused' : 'received', disk:'1'};
  };
  const pending = await replay(rows,record.start,row => report(row, lookup, send));
  assert.deepEqual(sent.map(s => s.path), ['saved-7','saved-9']);
  assert.deepEqual(pending,[{...record,refusals:1}]);
  assert.deepEqual(await replay(rows,record.start,async () => {throw Error()}),rows);
  assert.ok(!JSON.stringify([sent,pending]).includes(marker));
});

test('five refusals including the first send, independent of transport failures', async () => {
  const lookup = async () => ({...item,state:'complete',fileSize:1,endTime:item.startTime});
  const attempt = row => report(row,lookup,async () => ({status:'refused'}));
  let rows = [{...record}];
  assert.equal(await attempt(rows[0]),'retry');
  for (let n=1; n<5; n++) {
    rows = retryList(JSON.parse(JSON.stringify(rows)),record.start);
    assert.deepEqual(rows,[{...record,refusals:n}]);
    assert.deepEqual(await replay(rows,record.start,async () => {throw Error()}),rows);
    rows = await replay(rows,record.start,attempt);
  }
  assert.deepEqual(rows,[]);
  assert.deepEqual(await replay([record],record.start,
    row => report(row,lookup,async () => ({status:'none'}))),[]);
});

test('only a newer idle update, once per version', () => {
  assert.ok(shouldReload('1.9','1.10',false,'1.8'));
  for(const args of [['1.10',false,'1.10'], ['1.10',true], ['1.2',false], ['2x',false], ['1.9.0',false]]) {
    assert.ok(!shouldReload('1.9', ...args));
  }
});

test('both public keys match allowed native origins', () => {
  const manifest = require('./manifest.json');
  assert.deepEqual(manifest.permissions, [
    'downloads','downloads.ui','nativeMessaging','activeTab','storage','cookies','contextMenus','alarms','webRequest',
  ]);
  assert.equal(manifest.incognito,'not_allowed');
  assert.deepEqual(manifest.host_permissions, ['http://*/*','https://*/*']);
  assert.equal(manifest.version, '1.3.5');
  const identity = fs.readFileSync(__dirname+'/../crates/oriel-core/src/identity.rs','utf8');
  const ids = [...identity.matchAll(/extension_id: "([a-p]{32})"/g)].map(m => m[1]);
  // Chromium takes the first 128 bits of SHA-256(SPKI DER) and maps hex 0..f to a..p.
  const keys = [manifest.key, fs.readFileSync(__dirname+'/release.pub','utf8').trim()];
  assert.deepEqual(keys.map(key => crypto.createHash('sha256').update(Buffer.from(key,'base64'))
    .digest('hex').slice(0,32).replace(/./g,x => String.fromCharCode(97+parseInt(x,16)))), ids);
});
