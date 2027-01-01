const lifetime = 30000;
const maxBody = 2 * 1024 * 1024;
const urlEncoded = 'application/x-www-form-urlencoded';
const encoder = new TextEncoder();
const hex = '0123456789ABCDEF';

function header(headers, name) {
  return headers?.find(field => field.name.toLowerCase() === name)?.value?.trim();
}

function mediaType(value) {
  return value?.split(';', 1)[0].trim().toLowerCase();
}

function escapeField(value) {
  if (typeof value === 'string' && value.length > maxBody) return;
  const bytes = typeof value === 'string' ? encoder.encode(value) :
    value instanceof ArrayBuffer ? new Uint8Array(value) : undefined;
  if (!bytes || bytes.length > maxBody) return;
  let result = '';
  for (const byte of bytes) {
    if (byte === 32) result += '+';
    else if ((byte >= 48 && byte <= 57) || (byte >= 65 && byte <= 90) ||
        (byte >= 97 && byte <= 122) || [42,45,46,95].includes(byte)) {
      result += String.fromCharCode(byte);
    } else {
      result += '%' + hex[byte >> 4] + hex[byte & 15];
    }
    if (result.length > maxBody) return;
  }
  return result;
}

// Browsers list the fields by name, so the order they had on the page is lost. Values that share
// a name keep their order, and websites read fields by name.
function encodeFields(fields) {
  let query = '';
  for (const [name, values] of Object.entries(fields)) {
    const key = escapeField(name);
    if (key === undefined) return;
    for (const value of values) {
      const field = escapeField(value);
      if (field === undefined) return;
      const size = query.length + Number(query !== '') + key.length + 1 + field.length;
      if (size > maxBody) return;
      if (query) query += '&';
      query += key + '=' + field;
    }
  }
  return encoder.encode(query);
}

function packRaw(raw) {
  let length = 0;
  for (const part of raw) {
    if ('file' in part || !(part.bytes instanceof ArrayBuffer)) return;
    length += part.bytes.byteLength;
    if (length > maxBody) return;
  }
  const body = new Uint8Array(length);
  let offset = 0;
  for (const part of raw) {
    body.set(new Uint8Array(part.bytes), offset);
    offset += part.bytes.byteLength;
  }
  return body;
}

function base64(bytes) {
  let binary = '';
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 8192));
  }
  return btoa(binary);
}

// Undefined means an ordinary URL. Null means POST, but the browser owns the only usable copy.
export function createForms(webRequest, clock = globalThis) {
  const pending = new Map();
  const filter = {urls:['http://*/*','https://*/*'], types:['main_frame','sub_frame']};
  let listening = false;

  function forget(id) {
    const row = pending.get(id);
    if (!row) return;
    clock.clearTimeout(row.timer);
    pending.delete(id);
  }

  function beforeRequest({requestId, method, url, requestBody}) {
    forget(requestId);
    if (method !== 'POST') return;
    if (pending.size === 5) forget(pending.keys().next().value);
    pending.set(requestId, {url, requestBody, timer:clock.setTimeout(() => forget(requestId), lifetime)});
  }

  function requestHeaders({requestId, requestHeaders}) {
    const row = pending.get(requestId);
    if (!row) return;
    const type = header(requestHeaders, 'content-type');
    const origin = header(requestHeaders, 'origin') ?? '';
    const body = row.requestBody;
    delete row.requestBody;
    if (!type || mediaType(type) === 'multipart/form-data' || !body || 'error' in body) return;
    const bytes = body.raw ? packRaw(body.raw) :
      body.formData && mediaType(type) === urlEncoded ? encodeFields(body.formData) : undefined;
    if (bytes) row.form = {type, origin, bytes};
  }

  function responseHeaders({requestId, url, statusCode, responseHeaders}) {
    const row = pending.get(requestId);
    if (!row) return;
    const type = mediaType(header(responseHeaders, 'content-type'));
    const disposition = mediaType(header(responseHeaders, 'content-disposition'));
    if (['text/html','application/xhtml+xml'].includes(type) && disposition !== 'attachment') {
      forget(requestId);
      return;
    }
    row.url = url;
    row.responded = ![301,302,303,307,308].includes(statusCode);
  }

  const failed = ({requestId}) => forget(requestId);
  const events = [
    ['onBeforeRequest', beforeRequest, ['requestBody']],
    ['onBeforeSendHeaders', requestHeaders, ['requestHeaders','extraHeaders']],
    ['onHeadersReceived', responseHeaders, ['responseHeaders']],
    ['onErrorOccurred', failed],
  ];

  function listen(enabled) {
    if (enabled === listening) return;
    listening = enabled;
    for (const [event, callback, extra] of events) {
      if (!enabled) webRequest[event].removeListener(callback);
      else if (extra) webRequest[event].addListener(callback, filter, extra);
      else webRequest[event].addListener(callback, filter);
    }
    if (!enabled) for (const id of pending.keys()) forget(id);
  }

  function take(url) {
    const [first, ...others] = [...pending].filter(([, row]) => row.url === url && row.responded);
    if (!first) return;
    const [id, row] = first;
    forget(id);
    if (others.length) {
      // Keep one refusal for each remaining download so it cannot fall back to GET.
      for (const [, other] of others) {
        delete other.form;
        delete other.requestBody;
      }
      return null;
    }
    if (!row.form) return null;
    const {type, origin, bytes} = row.form;
    return {type, origin, body:base64(bytes)};
  }

  return {listen, take};
}
