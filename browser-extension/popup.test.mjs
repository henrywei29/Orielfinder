import {test} from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {access} from './takeover.mjs';

const settle = () => new Promise(resolve => setImmediate(resolve));

// As much of a page as popup.js needs.
class FakeElement {
  children = [];
  attributes = {};
  style = {};
  hidden = false;
  #classes = new Set();
  set className(value) { this.#classes = new Set(value.split(' ').filter(Boolean)); }
  get className() { return [...this.#classes].join(' '); }
  classList = {
    toggle:(name, on) => { if (on) this.#classes.add(name); else this.#classes.delete(name); },
  };
  append(child) { this.insertBefore(child); }
  insertBefore(child, next) {
    child.remove();
    child.parent = this;
    this.children.splice(next ? this.children.indexOf(next) : this.children.length, 0, child);
  }
  remove() {
    const siblings = this.parent?.children ?? [];
    if (siblings.includes(this)) siblings.splice(siblings.indexOf(this), 1);
  }
  replaceChildren(...children) {
    this.children = [];
    for (const child of children) this.append(child);
  }
  setAttribute(name, value) { this.attributes[name] = String(value); }
  removeAttribute(name) { delete this.attributes[name]; }
  closest(tag) { return this.tag === tag ? this : this.parent?.closest(tag); }
  hidePopover() { this.isOpen = false; }
}

const html = fs.readFileSync(new URL('popup.html', import.meta.url), 'utf8');
const css = fs.readFileSync(new URL('popup.css', import.meta.url), 'utf8');
let visits = 0;

async function open({
  url, answers = {}, takeover = false, granted = false, accept = () => true, siteQuestion, management,
} = {}) {
  const ids = {};
  for (const [tag, id] of html.matchAll(/<[^>]* id="([^"]+)"[^>]*>/g)) {
    ids[id] = Object.assign(new FakeElement(), {hidden:/ hidden>/.test(tag)});
  }
  const sent = [];
  const stored = {siteQuestion};
  const listeners = {};
  const page = {ids, sent, stored, prompts:0, closed:false, listeners};
  const scope = {
    document:{getElementById:id => ids[id], createElement:tag => Object.assign(new FakeElement(), {tag})},
    window:{close() { page.closed = true; }, addEventListener(type, run) { listeners[type] = run; }},
    setTimeout(run) { page.nextLook = run; return 1; },
    clearTimeout() {},
    chrome:{
      management,
      i18n:{getMessage:key => key},
      tabs:{query:async () => url ? [{url}] : []},
      runtime:{sendMessage:async message => {
        sent.push(message);
        const answer = answers[message.type];
        return typeof answer === 'function' ? answer(message) : answer ?? {status:'ok', takeover, rows:[]};
      }},
      storage:{
        session:{get:async () => ({takeover})},
        local:{get:async () => ({...stored}), set:async values => { Object.assign(stored, values); }},
      },
      permissions:{
        contains:async () => granted,
        request:async wanted => {
          page.prompts++;
          assert.deepEqual(wanted, access);
          granted = accept();
          return granted;
        },
      },
    },
  };
  const original = Object.fromEntries(Object.keys(scope).map(key => [key, globalThis[key]]));
  Object.assign(globalThis, scope);
  page.leave = () => Object.assign(globalThis, original);
  if (management) {
    const source = fs.readFileSync(new URL('popup.js', import.meta.url), 'utf8')
      .replace("'./turn.mjs'", "'./dev-turn.mjs'")
      .replace(/from '(\.\/[^']+)'/g, (_, file) => `from '${new URL(file, import.meta.url)}'`);
    await import('data:text/javascript,' + encodeURIComponent(source + '\n//' + ++visits));
  } else {
    await import('./popup.js?visit=' + ++visits);
  }
  await settle();
  return page;
}

test('a previously queued all-sites question stays hidden while Dev yields', async () => {
  let enabled = true;
  let enabledListener;
  let disabledListener;
  let releaseId;
  const page = await open({siteQuestion:'open', management:{
    get:async id => { releaseId = id; return {id, enabled}; },
    onEnabled:{addListener:listener => { enabledListener = listener; }},
    onDisabled:{addListener:listener => { disabledListener = listener; }},
    onInstalled:{addListener() {}}, onUninstalled:{addListener() {}},
  }});
  try {
    assert.equal(page.ids.question.hidden, true);
    assert.equal(page.ids.usual.hidden, false);
    enabled = false;
    disabledListener({id:releaseId});
    await settle();
    assert.equal(page.ids.question.hidden, false);
    enabled = true;
    enabledListener({id:releaseId});
    await settle();
    assert.equal(page.ids.question.hidden, true);
    assert.equal(page.ids.usual.hidden, false);
    assert.equal(page.stored.siteQuestion, 'open');
  } finally { page.leave(); }
});

const pause = {action:'pause', label:'Pause', icon:'P'};
const retry = {action:'resume', label:'Retry', icon:null};
const download = (id, fields) => ({id, name:id + '.pdf', text:'1 MB', tone:'plain', size:null, bar:.254, buttons:[pause], ...fields});

function pointer(target, fields) {
  return {target, pointerId:1, button:0, buttons:1, clientX:0, clientY:0, ...fields};
}

test('only a marked row dragged more than four pixels with the left button sends its exact id once', async () => {
  const id = '18446744073709551615';
  const page = await open({answers:{recent:{status:'ok', rows:[download(id, {drag:true}), download('other')]}}});
  try {
    const [row, other] = page.ids.downloads.children;
    const button = row.children[0].children[1].children[0];
    const move = fields => page.listeners.pointermove?.(pointer(row, fields));
    const drags = () => page.sent.filter(message => message.type === 'drag');
    const press = (root, event) => {
      page.listeners.pointerdown?.(event);
      root.onpointerdown?.(event);
    };
    for (const [root, event] of [[row, pointer(row, {button:2, buttons:2})], [row, pointer(button)], [other, pointer(other)]]) {
      press(root, event);
      move({clientX:9});
      page.listeners.pointerup?.(event);
      assert.deepEqual(drags(), []);
    }
    press(row, pointer(row));
    move({clientX:3});
    move({clientX:4});
    move({clientX:9, pointerId:2});
    assert.deepEqual(drags(), []);
    move({clientX:3, clientY:3});
    move({clientX:20});
    assert.deepEqual(drags(), [{type:'drag', id}]);
    assert.match(row.className, /\bcan-drag\b/);
    assert.match(css, /\.row\.can-drag\s*\{\s*user-select:\s*none\b/);
    let prevented = false;
    row.ondragstart?.({preventDefault() { prevented = true; }});
    assert.ok(prevented);
    page.listeners.pointerup?.(pointer(row));
    const click = {button:0, detail:1, preventDefault() { this.prevented = true; }, stopImmediatePropagation() { this.stopped = true; }};
    page.listeners.click?.(click);
    assert.ok(click.prevented && click.stopped);
    const nextClick = {...click, prevented:false, stopped:false};
    page.listeners.click?.(nextClick);
    assert.ok(!nextClick.prevented && !nextClick.stopped);
    await button.onclick();
    assert.ok(page.sent.some(msg => msg.type === 'act' && msg.id === id));
  } finally { page.leave(); }
});

test('refresh keeps a held row in place until release, before and after the drag request', async () => {
  let rows = [download('held', {drag:true})];
  const page = await open({answers:{recent:() => ({status:'ok', rows})}});
  try {
    const held = page.ids.downloads.children[0];
    held.onpointerdown?.(pointer(held));
    rows = [download('new')];
    await page.nextLook();
    assert.deepEqual(page.ids.downloads.children, [held]);
    page.listeners.pointermove?.(pointer(held, {clientX:7}));
    await page.nextLook();
    page.listeners.pointermove?.(pointer(held, {clientX:9}));
    assert.deepEqual(page.sent.filter(msg => msg.type === 'drag'), [{type:'drag', id:'held'}]);
    page.listeners.pointercancel?.(pointer(held));
    await page.nextLook();
    assert.deepEqual(read(page).map(row => row.name), ['new.pdf']);
  } finally { page.leave(); }
});

function read(page) {
  return page.ids.downloads.children.map(({className, children:[top, detail, track]}) => ({
    className,
    name:top.children[0].textContent,
    buttons:top.children[1].children.map(button => button.textContent),
    detail:detail.children.map(part => part.textContent).join(''),
    tone:detail.children[0].className,
    bar:track.hidden ? null : track.children[0].style.width || track.className,
  }));
}

test('the bubble draws each download the way OrielFolder describes it', async () => {
  const page = await open({answers:{recent:{status:'ok', rows:[
    download('new'), download('stream', {bar:'unknown'}),
    download('broken', {text:'No network', tone:'bad', size:'2 MB', bar:null, buttons:[retry]}),
    {id:'old', name:'old.pdf', text:'Not found', tone:'plain', gone:true, buttons:[]},
  ]}}});
  try {
    assert.deepEqual(read(page), [
      {className:'row', name:'new.pdf', buttons:['P'], detail:'1 MB', tone:'plain', bar:'25%'},
      {className:'row', name:'stream.pdf', buttons:['P'], detail:'1 MB', tone:'plain', bar:'track unknown'},
      {className:'row', name:'broken.pdf', buttons:['Retry'], detail:'No network · 2 MB', tone:'bad', bar:null},
      {className:'row gone', name:'old.pdf', buttons:[], detail:'Not found', tone:'plain', bar:null},
    ]);
    assert.equal(page.ids.note.textContent, '');
  } finally { page.leave(); }
});

test('the bubble follows the downloads without replacing a button under the mouse', async () => {
  let rows = [download('b'), download('a')];
  const page = await open({answers:{recent:() => ({status:'ok', rows})}});
  try {
    const buttonOf = place => page.ids.downloads.children[place].children[0].children[1].children[0];
    const button = buttonOf(1);
    rows = [download('c'), download('a', {bar:.5, text:'2 MB'})];
    await page.nextLook();
    assert.deepEqual(read(page).map(({name, detail, bar}) => [name, detail, bar]),
      [['c.pdf','1 MB','25%'], ['a.pdf','2 MB','50%']]);
    assert.equal(buttonOf(1), button);

    // Moved within the page, a button would lose the focus.
    const {insertBefore} = page.ids.downloads;
    page.ids.downloads.insertBefore = () => assert.fail('a row was moved without need');
    page.ids.downloads.append = page.ids.downloads.insertBefore;
    await page.nextLook();
    Object.assign(page.ids.downloads, {insertBefore});

    rows = [];
    await page.nextLook();
    assert.deepEqual(read(page), []);
    assert.equal(page.ids.note.textContent, 'empty');
  } finally { page.leave(); }
});

test('a button tells OrielFolder its download and its action, and the list is read again', async () => {
  const page = await open({answers:{recent:{status:'ok', rows:[download('18446744073709551615')]}}});
  try {
    page.sent.length = 0;
    await page.ids.downloads.children[0].children[0].children[1].children[0].onclick();
    assert.deepEqual(page.sent, [{type:'act', id:'18446744073709551615', action:'pause'}, {type:'recent'}]);
  } finally { page.leave(); }
});

test('without OrielFolder the bubble says so, and the folder of the site can still be chosen', async () => {
  const page = await open({url:'https://www.portal.test/a', answers:{
    recent:{status:'none'}, hello:{status:'ok', folders:['D:\\One','D:\\Two']},
  }});
  try {
    assert.equal(page.ids.note.textContent, 'offline');
    assert.deepEqual(read(page), []);
    assert.equal(page.ids.site.hidden, false);
    assert.equal(page.ids.host.textContent, 'portal.test');
    assert.equal(page.ids.folders.textContent, 'D:\\One\nD:\\Two');
    await page.ids.choose.onclick();
    assert.deepEqual(page.sent.at(-1), {type:'choose', host:'portal.test'});
    assert.equal(page.closed, true);
  } finally { page.leave(); }
});

test('a site without a rule saves to the usual folder, and without a site or an answer there is none', async () => {
  const plain = await open({url:'https://portal.test/', answers:{hello:{status:'ok', folders:[]}}});
  try { assert.equal(plain.ids.folders.textContent, 'downloadsFolder'); } finally { plain.leave(); }
  const none = await open({url:'chrome://settings'});
  try { assert.equal(none.ids.site.hidden, true); } finally { none.leave(); }
  const silent = await open({url:'https://portal.test/', answers:{hello:() => null}});
  try { assert.equal(silent.ids.site.hidden, true); } finally { silent.leave(); }
});

test('an upgraded bubble offers permission only while takeover is on and access is withheld', async () => {
  for (const [takeover, granted] of [[false,false], [true,true], [true,false]]) {
    let accepted = false;
    const page = await open({takeover, granted, accept:() => accepted});
    try {
      const allow = page.ids['allow-takeover'];
      assert.equal(allow.hidden, !takeover || granted);
      assert.equal(page.prompts, 0);
      if (allow.hidden) continue;
      await allow.onclick();
      assert.equal(allow.hidden, false);
      accepted = true;
      await allow.onclick();
      assert.equal(allow.hidden, true);
      assert.equal(page.prompts, 2);
    } finally { page.leave(); }
  }
});

const portal = {url:'https://www.portal.test/a', takeover:true, granted:true};
const siteOf = ({ids}) => ({
  text:ids.folders.textContent, note:ids['site-note'].textContent ?? '',
  shown:['stop','choose','resume'].filter(id => !ids[id].hidden),
});

test('the small cross opens a menu that pauses the site once or for good, and the site can come back', async () => {
  const page = await open({...portal, answers:{
    pauseSite:({always}) => ({status:'ok', paused:always ? 'always' : 'once', clickAgain:!always}),
    resumeSite:{status:'ok'},
  }});
  try {
    assert.deepEqual(siteOf(page), {text:'downloadsFolder', note:'', shown:['stop','choose']});
    // The browser itself opens the menu, and closes it on a click elsewhere.
    assert.match(html, /id="stop"[^>]* popovertarget="stop-menu"/);
    assert.match(html, /id="stop-menu" popover>/);

    const paused = {text:'notTakenOver', shown:['resume']};
    for (const [button, always, note] of [['stop-once',false,'clickAgain'], ['stop-always',true,'']]) {
      page.ids['stop-menu'].isOpen = true;
      page.sent.length = 0;
      await page.ids[button].onclick();
      assert.equal(page.ids['stop-menu'].isOpen, false);
      assert.deepEqual(page.sent[0], {type:'pauseSite', always, host:'portal.test'});
      assert.deepEqual(siteOf(page), {...paused, note});
      await page.ids.resume.onclick();
      assert.deepEqual(siteOf(page), {text:'downloadsFolder', note:'', shown:['stop','choose']});
    }
  } finally { page.leave(); }
});

test('a download that moves back alone leaves the site as it was, and a failure is said', async () => {
  let reply = {status:'ok'};
  const page = await open({...portal, answers:{pauseSite:() => reply}});
  try {
    await page.ids['stop-once'].onclick();
    assert.deepEqual(siteOf(page), {text:'downloadsFolder', note:'', shown:['stop','choose']});
    for (reply of [null, {status:'none'}]) {
      await page.ids['stop-always'].onclick();
      assert.deepEqual(siteOf(page), {text:'downloadsFolder', note:'offline', shown:['stop','choose']});
    }
  } finally { page.leave(); }
});

test('a site that is paused already says so, and where nothing is taken over there is nothing to pause', async () => {
  const hello = {status:'ok', folders:['D:\\One'], takeover:true, paused:'always'};
  const paused = await open({...portal, answers:{hello}});
  try { assert.deepEqual(siteOf(paused).shown, ['resume']); } finally { paused.leave(); }
  for (const options of [
    {...portal, granted:false, answers:{hello}}, {...portal, takeover:false},
    {...portal, url:'http://printer/scan'},
  ]) {
    const page = await open(options);
    try { assert.deepEqual(siteOf(page).shown, ['choose']); } finally { page.leave(); }
  }
});

test('after the installation the bubble asks once about all sites', async () => {
  let accepted = false;
  const page = await open({takeover:true, siteQuestion:'open', accept:() => accepted, answers:{allowAllSites:{status:'ok'}}});
  try {
    const isAsking = () => !page.ids.question.hidden && page.ids.usual.hidden;
    assert.equal(isAsking(), true);
    const refused = page.ids['allow-all'].onclick();
    assert.equal(page.prompts, 1, 'the browser accepts the request only within the click');
    await refused;
    assert.deepEqual([isAsking(), page.stored.siteQuestion], [true, 'open']);
    accepted = true;
    await page.ids['allow-all'].onclick();
    assert.equal(isAsking(), false);
    assert.equal(page.sent.some(({type}) => type === 'allowAllSites'), true);
    assert.equal(page.stored.siteQuestion, 'allowing', 'the worker finishes it');
  } finally { page.leave(); }

  const later = await open({takeover:true, siteQuestion:'open'});
  try {
    await later.ids.later.onclick();
    assert.deepEqual([later.ids.question.hidden, later.ids.usual.hidden, later.prompts], [true, false, 0]);
    assert.equal(later.stored.siteQuestion, 'answered');
    assert.equal(later.ids['allow-takeover'].hidden, false, 'the usual way stays');
  } finally { later.leave(); }

  const answered = await open({takeover:true, siteQuestion:'answered'});
  try { assert.equal(answered.ids.question.hidden, true); } finally { answered.leave(); }
});
