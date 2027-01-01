export function hostname(raw) {
  try {
    const url = new URL(raw);
    const page = url.protocol === 'blob:' ? new URL(url.origin) : url;
    if (['https:', 'http:'].includes(page.protocol)) {
      return page.hostname.replace(/^\[|\]$|\.$/g, '').replace(/^(www\.)+/, '');
    }
  } catch {}
  return '';
}

function safePart(name) {
  return typeof name === 'string' && name.length > 0 && name.length <= 255 &&
    !/[<>:"/\\|?*\x00-\x1f]|[ .]$/.test(name) &&
    !/^(con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³]) *(?:\.|$)/i.test(name);
}

export function locationRequest(item) {
  const referrer = hostname(item.referrer);
  const initial = hostname(item.url);
  const final = hostname(item.finalUrl);
  if (referrer || (initial && final && initial !== final)) {
    return {type:'where', referrer, initial, final};
  }
}

// The timeout covers persistence too. No continuation calls suggest independently.
export async function determine(item, suggest, send, save) {
  let timer;
  let expired = false;
  const deadline = performance.now() + 800;
  const timeout = new Promise(resolve => {
    timer = setTimeout(() => { expired = true; resolve(); }, 800);
  });
  async function choose() {
    const request = locationRequest(item);
    if (!request) return;
    const {referrer, initial, final} = request;
    const reply = await send(request);
    if (expired || performance.now() >= deadline || reply?.v !== 1 || reply.status !== 'match') return;
    const {host, folder} = reply;
    if (!host || (host !== referrer && !(host === initial && final && initial !== final))) return;
    const start = Date.parse(item.startTime);
    if (!Number.isFinite(start)) return;
    await save({id:item.id, host, start});
    if (typeof folder === 'string' && folder.split('/').every(safePart) && safePart(item.filename)) {
      return {filename:folder+'/'+item.filename, conflictAction:'uniquify'};
    }
  }
  const choice = await Promise.race([choose(), timeout]).catch(() => undefined);
  clearTimeout(timer);
  if (choice && performance.now() < deadline) suggest(choice);
  else suggest();
}

export function completion(row, item) {
  if (item?.state !== 'complete' || item.id !== row.id || Date.parse(item.startTime) !== row.start ||
      !item.filename || item.exists === false || !Number.isSafeInteger(item.fileSize) || item.fileSize < 0) return null;
  const end = Date.parse(item.endTime);
  if (!Number.isFinite(end) || end < row.start) return null;
  return {type:'done', host:row.host, start:row.start, end, path:item.filename, size:item.fileSize};
}

export function retryList(rows, now) {
  const unique = new Map();
  for (const {id,host,start,refusals} of rows) {
    if (start <= now && now-start <= 7*86400000) {
      const row = {id,host,start};
      if (Number.isInteger(refusals) && refusals > 0) row.refusals = refusals;
      unique.set(id, row);
    }
  }
  return [...unique.values()].sort((a,b) => b.start-a.start).slice(0,200);
}

// Look up the path again on every attempt. Neither storage area keeps filenames.
export async function report(row, lookup, send) {
  const item = await lookup(row.id);
  if (item?.state === 'in_progress' && Date.parse(item.startTime) === row.start) return 'active';
  const message = completion(row, item);
  if (!message) return 'discard';
  const reply = await send(message);
  if (reply.status === 'refused') {
    row.refusals = (row.refusals ?? 0) + 1;
    return row.refusals < 5 ? 'retry' : 'discard';
  }
  if (reply.status !== 'received' && reply.status !== 'none') throw Error();
  return reply.disk;
}

export async function replay(rows, now, attempt) {
  const live = retryList(rows, now);
  const pending = [];
  for (const [index, row] of live.entries()) {
    try {
      const result = await attempt(row);
      if (result === 'retry' || result === 'active') pending.push(row);
    } catch {
      // A transport outage affects the whole queue, a refused file only itself.
      return pending.concat(live.slice(index));
    }
  }
  return pending;
}

export function shouldReload(current, disk, busy, tried) {
  if (busy || typeof disk !== 'string' || !/^\d{1,5}(\.\d{1,5}){0,3}$/.test(disk)) return false;
  const newer = version => {
    const old = version.split('.').map(Number);
    const next = disk.split('.').map(Number);
    for (let i=0; i<4; i++) {
      const diff = (next[i] || 0) - (old[i] || 0);
      if (diff) return diff > 0;
    }
    return false;
  };
  return newer(current) && (!tried || newer(tried));
}
