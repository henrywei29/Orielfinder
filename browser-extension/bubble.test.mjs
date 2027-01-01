import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createBubble} from './bubble.mjs';

const settle = () => new Promise(resolve => setImmediate(resolve));

function fixture({replies = [], window = {id:3, focused:true, state:'normal'}, openPopup} = {}) {
  const sent = [];
  const badge = {};
  const opened = [];
  const timers = new Map();
  let lastTimer = 0;
  const api = {
    action:{
      async setBadgeText({text}) { badge.text = text; },
      async setBadgeBackgroundColor({color}) { badge.color = color; },
      async setBadgeTextColor() {},
      openPopup:openPopup ?? (async options => { opened.push(options); }),
    },
    windows:{getLastFocused:async () => window},
  };
  const clock = {
    setTimeout(run, delay) {
      timers.set(++lastTimer, {run, delay});
      return lastTimer;
    },
    clearTimeout(id) { timers.delete(id); },
  };
  const bubble = createBubble(api, {clock, send:async message => {
    sent.push(message.type);
    const reply = replies.shift();
    if (!reply) throw Error('not connected');
    return reply;
  }});
  const fire = async () => {
    const [[id, {run}]] = timers;
    timers.delete(id);
    run();
    await settle();
  };
  const delays = () => [...timers.values()].map(({delay}) => delay);
  return {bubble, sent, badge, opened, fire, delays};
}

test('the icon follows the downloads until nothing goes on', async () => {
  const run = fixture({replies:[
    {status:'ok', working:2, news:'failed', next:7000},
    {status:'ok', working:0, news:'done', next:null},
  ]});
  await run.bubble.refresh();
  assert.deepEqual(run.badge, {text:'2', color:'#1668dc'});
  assert.deepEqual(run.delays(), [7000]);
  await run.fire();
  assert.deepEqual(run.badge, {text:'✓', color:'#0f7b0f'});
  assert.deepEqual(run.delays(), []);
});

test('a failure is marked, and looking at the bubble clears the mark', async () => {
  const list = {status:'ok', rows:[{id:'1'}], working:0, next:null};
  const run = fixture({replies:[{status:'ok', working:0, news:'failed', next:null}, list]});
  await run.bubble.refresh();
  assert.deepEqual(run.badge, {text:'!', color:'#c42b1c'});
  assert.equal(await run.bubble.recent(), list);
  assert.equal(run.badge.text, '');
});

test('there is never more than one next look', async () => {
  const run = fixture({replies:[
    {status:'ok', working:1, next:5000}, {status:'ok', working:1, rows:[], next:4000},
  ]});
  await run.bubble.refresh();
  await run.bubble.recent();
  assert.deepEqual(run.delays(), [4000]);
});

test('without OrielFolder the icon shows nothing and stops asking', async () => {
  const run = fixture({replies:[{status:'ok', working:1, next:5000}, {status:'none'}]});
  await run.bubble.refresh();
  await run.fire();
  assert.equal(run.badge.text, '');
  assert.deepEqual(run.delays(), []);
  await run.bubble.refresh();
  assert.equal(run.badge.text, '');
  await assert.rejects(run.bubble.recent());
});

test('the bubble opens in the window that the user works with', async () => {
  const run = fixture({replies:[{status:'ok', working:1, next:5000}]});
  await run.bubble.announce();
  assert.deepEqual(run.opened, [{windowId:3}]);
  assert.equal(run.badge.text, '1');
});

test('the bubble stays away from other programs and full-screen pages', async () => {
  for (const window of [
    {id:3, focused:false, state:'normal'}, {id:3, focused:true, state:'fullscreen'},
  ]) {
    const run = fixture({window, replies:[{status:'ok', working:1, next:5000}]});
    await run.bubble.announce();
    assert.deepEqual(run.opened, []);
    assert.equal(run.badge.text, '1', 'the icon still tells');
  }
});

test('a bubble that cannot open is no failure', async () => {
  const openPopup = async () => { throw Error('it is already open'); };
  const run = fixture({openPopup, replies:[{status:'ok', working:1, next:5000}]});
  await run.bubble.announce();
  assert.equal(run.badge.text, '1');
});
