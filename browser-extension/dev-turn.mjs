// Deployed as turn.mjs in the Dev extension.
export const releaseId = 'kfchmangjffafhlpapahinahggfokmml';
let changes = 0;

export async function getRelease() {
  const before = changes;
  const extension = await chrome.management?.get(releaseId).catch(() => null);
  // A notification can arrive while a query is in flight.
  return before === changes ? extension : getRelease();
}

export async function whenActive(run, otherwise = () => {}) {
  // An older loaded manifest can lack this API until the worker reloads.
  if (!chrome.management || (await getRelease())?.enabled) return otherwise();
  return run();
}

export function onTurnChange(listener) {
  const changed = info => {
    if ((typeof info === 'string' ? info : info.id) !== releaseId) return;
    changes++;
    return listener();
  };
  const management = chrome.management;
  management?.onEnabled.addListener(changed);
  management?.onDisabled.addListener(changed);
  management?.onInstalled.addListener(changed);
  management?.onUninstalled.addListener(changed);
  return listener();
}
