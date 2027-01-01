import {hostname} from './logic.mjs';
import {access} from './takeover.mjs';
import {onTurnChange, whenActive} from './turn.mjs';

const refreshMs = 1000;
const localize = key => chrome.i18n.getMessage(key);
const byId = id => document.getElementById(id);
const ask = message => chrome.runtime.sendMessage(message).catch(() => null);

function element(tag, className, parent) {
  const created = document.createElement(tag);
  created.className = className;
  parent?.append(created);
  return created;
}

const shown = new Map();
let press;
let suppressClick = false;

function armDrag(event, id) {
  if (event.button !== 0 || event.target.closest('button')) return;
  press = {id, pointerId:event.pointerId, x:event.clientX, y:event.clientY, sent:false};
}

window.addEventListener('pointermove', event => {
  if (!press || event.pointerId !== press.pointerId) return;
  if (!(event.buttons & 1)) {
    press = undefined;
    return;
  }
  if (press.sent || Math.hypot(event.clientX - press.x, event.clientY - press.y) <= 4) return;
  press.sent = suppressClick = true;
  void ask({type:'drag', id:press.id});
});

function releaseDrag(event) {
  if (event.pointerId === press?.pointerId) press = undefined;
}
window.addEventListener('pointerup', releaseDrag);
window.addEventListener('pointercancel', releaseDrag);
window.addEventListener('blur', () => { press = undefined; });
window.addEventListener('pointerdown', event => {
  if (event.button === 0) suppressClick = false;
}, true);
window.addEventListener('click', event => {
  if (!suppressClick || event.button !== 0 || event.detail === 0) return;
  suppressClick = false;
  event.preventDefault();
  event.stopImmediatePropagation();
}, true);

function createRow() {
  const root = element('div', 'row');
  const top = element('div', 'top', root);
  const name = element('span', 'name', top);
  const buttons = element('span', 'top', top);
  const detail = element('div', 'detail', root);
  const state = element('span', '', detail);
  const size = element('span', '', detail);
  const track = element('div', 'track', root);
  track.setAttribute('role', 'progressbar');
  return {root, name, buttons, state, size, track, bar:element('div', 'bar', track)};
}

function createButton(id, {action, label, icon}) {
  const button = element('button', icon ? 'glyph' : 'text');
  button.textContent = icon ?? label;
  if (icon) {
    button.title = label;
    button.setAttribute('aria-label', label);
  }
  button.onclick = async () => {
    button.disabled = true;
    await ask({type:'act', id, action});
    button.disabled = false;
    await refresh();
  };
  return button;
}

function updateRow(row, download) {
  const {id, name, text, tone, size, bar, gone, buttons, drag} = download;
  row.root.classList.toggle('gone', !!gone);
  const canDrag = drag === true;
  row.root.classList.toggle('can-drag', canDrag);
  row.root.onpointerdown = canDrag ? event => armDrag(event, id) : null;
  row.root.ondragstart = canDrag ? event => event.preventDefault() : null;
  row.name.textContent = row.name.title = name;
  row.state.textContent = text;
  row.state.className = tone;
  row.size.textContent = size ? ' · ' + size : '';

  row.track.hidden = bar === undefined || bar === null;
  row.track.classList.toggle('unknown', bar === 'unknown');
  const percent = Number.isFinite(bar) ? Math.round(bar * 100) : undefined;
  row.bar.style.width = percent === undefined ? '' : percent + '%';
  if (percent === undefined) row.track.removeAttribute('aria-valuenow');
  else row.track.setAttribute('aria-valuenow', percent);

  // The same buttons stay, so that they keep the focus and the mouse.
  const kind = JSON.stringify(buttons);
  if (row.kind !== kind) {
    row.kind = kind;
    row.buttons.replaceChildren(...buttons.map(button => createButton(id, button)));
  }
}

function showDownloads(downloads) {
  const list = byId('downloads');
  const ids = new Set(downloads.map(({id}) => id));
  for (const [id, {root}] of shown) {
    if (ids.has(id)) continue;
    root.remove();
    shown.delete(id);
  }
  downloads.forEach((download, place) => {
    if (!shown.has(download.id)) shown.set(download.id, createRow());
    const row = shown.get(download.id);
    updateRow(row, download);
    if (list.children[place] !== row.root) list.insertBefore(row.root, list.children[place]);
  });
}

let timer;
async function refresh() {
  clearTimeout(timer);
  const reply = await ask({type:'recent'});
  const isConnected = reply?.status === 'ok';
  const downloads = isConnected ? reply.rows : [];
  // Updating or moving the held row can interrupt the browser's mouse gesture.
  if (!press) {
    showDownloads(downloads);
    byId('note').textContent = !isConnected ? localize('offline') : downloads.length ? '' : localize('empty');
  }
  clearTimeout(timer);
  timer = setTimeout(refresh, refreshMs);
}

// OrielFolder does not keep names without a dot, such as those of devices at home.
const canBePaused = host => /[.:]/.test(host);

// `paused` is `once`, `always` or nothing.
function showTakeover({host, folders, isTakingOver}, paused) {
  const usual = folders.length ? folders.join('\n') : localize('downloadsFolder');
  byId('folders').textContent = paused ? localize('notTakenOver') : usual;
  byId('stop').hidden = !!paused || !isTakingOver || !canBePaused(host);
  byId('choose').hidden = !!paused;
  byId('resume').hidden = !paused;
}

function connectStopMenu(site) {
  const stop = byId('stop');
  stop.title = localize('stopTakeover');
  stop.setAttribute('aria-label', stop.title);

  async function change(button, message) {
    byId('stop-menu').hidePopover();
    button.disabled = true;
    const reply = await ask({...message, host:site.host});
    button.disabled = false;
    const isDone = reply?.status === 'ok';
    if (isDone) showTakeover(site, reply.paused);
    byId('site-note').textContent = !isDone ? localize('offline') : reply.clickAgain ? localize('clickAgain') : '';
    await refresh();
  }
  for (const [id, label, message] of [
    ['stop-once', 'pauseOnce', {type:'pauseSite', always:false}],
    ['stop-always', 'pauseAlways', {type:'pauseSite', always:true}],
    ['resume', 'resumeTakeover', {type:'resumeSite'}],
  ]) {
    const button = byId(id);
    button.textContent = localize(label);
    button.onclick = () => change(button, message);
  }
}

function showSite(site, paused) {
  const {host} = site;
  byId('host').textContent = host;
  showTakeover(site, paused);
  connectStopMenu(site);
  const choose = byId('choose');
  choose.textContent = localize('change');
  choose.title = localize('choose');
  choose.onclick = async () => {
    if ((await ask({type:'choose', host}))?.status === 'ok') window.close();
  };
  byId('site').hidden = false;
}

function toggleQuestion(isOpen) {
  byId('question').hidden = !isOpen;
  byId('usual').hidden = isOpen;
}

// Only a click may ask the browser for the permission, so nothing is awaited before that.
function showQuestion() {
  const answer = siteQuestion => chrome.storage.local.set({siteQuestion}).catch(() => {});
  byId('question-text').textContent = localize('allowAllQuestion');
  byId('allow-all').textContent = localize('allowAll');
  byId('later').textContent = localize('later');
  byId('allow-all').onclick = async () => {
    void answer('allowing');
    if (!await chrome.permissions.request(access).catch(() => false)) {
      await answer('open');
      return;
    }
    await ask({type:'allowAllSites'});
    toggleQuestion(false);
    await showSettings();
  };
  byId('later').onclick = async () => {
    await answer('answered');
    toggleQuestion(false);
  };
  toggleQuestion(true);
}

async function showSettings() {
  const [tab] = await chrome.tabs.query({active:true, currentWindow:true});
  const host = hostname(tab?.url);
  const reply = await ask({type:'hello', host});
  const {takeover} = await chrome.storage.session.get('takeover');
  const isTurnedOn = (reply?.takeover ?? takeover) === true;
  const isPermitted = await chrome.permissions.contains(access).catch(() => false);
  if (host && reply?.status === 'ok') {
    const site = {host, folders:reply.folders ?? [], isTakingOver:isTurnedOn && isPermitted};
    showSite(site, site.isTakingOver ? reply.paused : undefined);
  }
  if (!isTurnedOn || isPermitted) return;
  const allow = byId('allow-takeover');
  allow.textContent = localize('allowTakeover');
  allow.hidden = false;
  allow.onclick = async () => {
    if (!await chrome.permissions.request(access).catch(() => false)) return;
    allow.hidden = true;
    await showSettings();
  };
}


const {siteQuestion} = await chrome.storage.local.get('siteQuestion');
if (siteQuestion === 'open' || siteQuestion === 'allowing') {
  void whenActive(showQuestion);
  onTurnChange(() => void chrome.storage.local.get('siteQuestion').then(({siteQuestion}) => {
    if (siteQuestion === 'open' || siteQuestion === 'allowing') {
      return whenActive(showQuestion, () => toggleQuestion(false));
    }
  }).catch(() => {}));
}
void refresh();
void showSettings();
