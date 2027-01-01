import {test} from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';

const identity = fs.readFileSync(new URL('../crates/oriel-core/src/identity.rs', import.meta.url), 'utf8');
const release = identity.match(/pub const RELEASE:[^}]*extension_id: "([a-p]{32})"/)[1];
let visits = 0;

const settle = () => new Promise(resolve => setImmediate(resolve));

async function open(t, enabled, change = async () => {}) {
  const children = [];
  const calls = [];
  const listeners = {};
  const addEvent = name => ({addListener:listener => { listeners[name] = listener; }});
  const original = {chrome:globalThis.chrome, document:globalThis.document};
  t.after(() => Object.assign(globalThis, original));
  globalThis.document = {
    getElementById:id => id === 'usual' ? {
      after:(...items) => children.push(...items), append:(...items) => children.push(...items),
    } : null,
    createElement:tag => ({tag, style:{}, children:[], append(...items) { this.children.push(...items); },
      setAttribute(name, value) { this[name] = String(value); },
      classList:{toggle(name, value) { this[name] = value; }} }),
  };
  globalThis.chrome = {
    runtime:{id:'dev'},
    management:{
      async get(id) {
        calls.push(['get', id]);
        if (enabled === undefined) throw new Error('not installed');
        return {enabled};
      },
      async setEnabled(id, value) {
        calls.push(['set', id, value]);
        await change(id, value);
        enabled = value;
      },
      onEnabled:addEvent('enabled'), onDisabled:addEvent('disabled'),
      onInstalled:addEvent('installed'), onUninstalled:addEvent('uninstalled'),
    },
  };
  const source = fs.readFileSync(new URL('dev.mjs', import.meta.url), 'utf8')
    .replace("'./turn.mjs'", `'${new URL('dev-turn.mjs', import.meta.url)}'`);
  await import('data:text/javascript,' + encodeURIComponent(source + '\n//' + ++visits));
  assert.deepEqual(calls, [['get', release]]);
  const row = children.find(child => child.children.some(item => item.tag === 'button'));
  const external = async (event, value) => {
    enabled = value;
    listeners[event]({id:release, enabled});
    await settle();
  };
  return {row, buttons:row?.children ?? [], status:children.find(item => item.role === 'status'), calls, external};
}

test('the Dev popup hides the switch when release is not installed', async t => {
  const {row, external} = await open(t);
  assert.equal(row.hidden, true);
  await external('installed', true);
  assert.equal(row.hidden, false);
  await external('uninstalled', undefined);
  assert.equal(row.hidden, true);
});

const selection = buttons => buttons.map(button => [button['aria-pressed'], button.classList.main]);
const devSelected = [['true', true], ['false', false]];
const releaseSelected = [['false', false], ['true', true]];
const sets = calls => calls.filter(([method]) => method === 'set');

test('the switch always shows two equal buttons and never disables Dev', async t => {
  const ready = Promise.withResolvers();
  const {row, buttons, calls} = await open(t, true, () => ready.promise);
  const [dev, formal] = buttons;
  assert.equal(row.hidden, false);
  assert.equal(row.style.display, 'grid');
  assert.equal(row.style.gridTemplateColumns, 'repeat(2, minmax(0, 1fr))');
  assert.deepEqual(buttons.map(button => button.textContent), ['用 Dev 版', '用正式版']);
  assert.deepEqual(selection(buttons), releaseSelected);
  await formal.onclick();
  assert.deepEqual(sets(calls), []);
  const pending = dev.onclick();
  assert.ok(buttons.every(button => button.disabled));
  await dev.onclick();
  assert.deepEqual(sets(calls), [['set', release, false]]);
  ready.resolve();
  await pending;
  assert.ok(buttons.every(button => !button.disabled));
  assert.deepEqual(selection(buttons), devSelected);
  await dev.onclick();
  await formal.onclick();
  assert.deepEqual(sets(calls), [['set', release, false], ['set', release, true]]);
  assert.deepEqual(selection(buttons), releaseSelected);
});

for (const enabled of [false, true]) {
  test('a failed switch reflects the real state and permits retry: ' + enabled, async t => {
    let fail = true;
    const {buttons, calls, status} = await open(t, enabled, async () => {
      if (fail) throw new Error('denied');
    });
    const button = buttons[enabled ? 0 : 1];
    await button.onclick();
    assert.deepEqual(sets(calls), [['set', release, !enabled]]);
    assert.equal(status.textContent, '没能切换');
    assert.ok(buttons.every(button => !button.disabled));
    assert.deepEqual(selection(buttons), enabled ? releaseSelected : devSelected);
    fail = false;
    await button.onclick();
    assert.deepEqual(sets(calls), Array(2).fill(['set', release, !enabled]));
    assert.equal(status.textContent, '');
  });
}

test('external changes update both buttons while the popup is open', async t => {
  const {buttons, calls, external} = await open(t, false);
  assert.deepEqual(selection(buttons), devSelected);
  await external('enabled', true);
  assert.deepEqual(selection(buttons), releaseSelected);
  await external('disabled', false);
  assert.deepEqual(selection(buttons), devSelected);
  assert.deepEqual(sets(calls), []);
});
